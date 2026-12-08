// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { assertAdapter } from "../core/adapter.mjs";
import { squash } from "../core/terminal.mjs";
import hermes, { configYaml, createHermesCliAdapter, MOCK_API_KEY, versionOf } from "./hermes-cli.mjs";

let home;
beforeEach(() => {
    home = mkdtempSync(join(tmpdir(), "hm-adapter-"));
});
afterEach(() => rmSync(home, { recursive: true, force: true }));

const ctx = (over = {}) => ({ exe: "/opt/hermes/bin/hermes", home, mock: { url: "http://127.0.0.1:4000" }, driver: { os: "linux" }, ...over });
const fake = (over = {}) => createHermesCliAdapter({ run: async () => "Hermes Agent v0.19.0 (2026.7.20)\nInstall directory: /x\n", env: {}, now: () => 1_800_000_000_000, ...over });

describe("the Hermes Agent adapter", () => {
    it("has every adapter method and says it is a command-line product that takes a mock endpoint", () => {
        expect(() => assertAdapter(hermes, "hermes-cli")).not.toThrow();
        expect(hermes.describe()).toMatchObject({ id: "hermes-cli", kind: "cli", acceptsMockEndpoint: true });
    });
    it("reads the version number from the first line of what the program reports", async () => {
        expect(versionOf("Hermes Agent v0.19.0 (2026.7.20)\nPython: 3.11")).toBe("0.19.0");
        expect(versionOf("Hermes Agent v1.0.0 (2026.9.24)")).toBe("1.0.0");
        expect(await fake().version(ctx())).toBe("0.19.0");
    });
    it("names the mock as the custom provider's endpoint", () => {
        expect(configYaml({ url: "http://127.0.0.1:4000" })).toBe("model:\n  default: mock-model\n  provider: custom\n  base_url: http://127.0.0.1:4000/v1\n");
    });
    it("gives the product the mock's made-up key, stops its lazy installs, and leaves the rest of the environment out", async () => {
        const a = fake({ env: { PATH: "/usr/bin", LANG: "C.UTF-8", HOME: "/home/person", OPENAI_API_KEY: "REAL", HERMES_HOME: "/home/person/.hermes", NOUS_API_KEY: "REAL2", AGENTMUX_AGENT_ID: "x", GH_TOKEN: "t" } });
        const { env } = await a.settings(ctx());
        expect(env).toMatchObject({ PATH: "/usr/bin", LANG: "C.UTF-8", HOME: home, HERMES_HOME: join(home, "hermes"), HERMES_DISABLE_LAZY_INSTALLS: "1", OPENAI_API_KEY: MOCK_API_KEY });
        expect(Object.keys(env).filter((k) => /AGENTMUX|NOUS|GH_TOKEN/.test(k))).toEqual([]);
        expect(JSON.stringify(env)).not.toContain("REAL");
    });
    it("writes the configuration and a fresh 'up to date' answer for the update check into the run's own folder", async () => {
        const r = await fake().settings(ctx());
        expect(readFileSync(join(home, "hermes", "config.yaml"), "utf8")).toContain("http://127.0.0.1:4000/v1");
        expect(JSON.parse(readFileSync(join(home, "hermes", ".update_check"), "utf8"))).toEqual({ ts: 1_800_000_000, behind: 0, rev: null, ver: "0.19.0" });
        expect(r.firstRunQuestionsAnswered).toBe(true);
    });
    it("empties the whole folder for a fresh run, and only the work folder for the others", async () => {
        const a = fake();
        await a.settings(ctx());
        writeFileSync(join(home, "hermes", "state.db"), "x");
        writeFileSync(join(home, "work", "left-behind.txt"), "x");
        await a.settings(ctx());
        expect(existsSync(join(home, "hermes", "state.db"))).toBe(true);
        expect(existsSync(join(home, "work", "left-behind.txt"))).toBe(false);
        await a.settings(ctx({ fresh: true }));
        expect(existsSync(join(home, "hermes", "state.db"))).toBe(false);
    });
    it("starts the classic command-line mode in the work folder through the driver's terminal, and hangs up and quits the tree to stop", async () => {
        const a = fake();
        const calls = [];
        let got;
        const driver = { os: "linux", spawnPty: async (o) => ((got = o), { pid: 7, startedAt: 5, terminal: { quit: () => calls.push("hangup") } }), quit: async (pids) => calls.push(["quit", pids]) };
        const s = await a.settings(ctx({ driver }));
        const launched = await a.launch(ctx({ driver, ...s }));
        expect(got).toMatchObject({ exe: "/opt/hermes/bin/hermes", args: ["--cli"], cwd: s.work });
        expect(a.processTree(ctx(), launched)).toEqual({ roots: [7], installPath: null, daemons: [] });
        await a.stop(ctx({ driver, tree: [7, 8] }));
        expect(calls).toEqual(["hangup", ["quit", [7, 8]]]);
    });
    it("is ready when the input box is drawn after the banner and the status line, not when the banner is", () => {
        const { promptReady, submit } = hermes.terminal();
        const banner = "Welcome to Hermes Agent! Type your message or /help for commands.\r\n ⚕ mock-model │ ctx -- │ [░░░░░░░░░░] -- │ 9s";
        expect(promptReady.test(squash(banner))).toBe(false);
        expect(promptReady.test(squash(`${banner}\r\n────\r\n❯ \r\n────`))).toBe(true);
        expect(submit).toBe("\r");
    });
    it("is not installed by the harness yet, and its sessions are a later stage", async () => {
        await expect(hermes.install()).rejects.toThrow(/give the path/);
        await expect(hermes.session()).rejects.toThrow(/later stage/);
    });
});
