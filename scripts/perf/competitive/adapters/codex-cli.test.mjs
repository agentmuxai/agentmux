// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { assertAdapter } from "../core/adapter.mjs";
import { squash } from "../core/terminal.mjs";
import codex, { configToml, createCodexCliAdapter, MOCK_API_KEY, QUIET_FEATURES } from "./codex-cli.mjs";

let home;
beforeEach(() => {
    home = mkdtempSync(join(tmpdir(), "cx-adapter-"));
});
afterEach(() => rmSync(home, { recursive: true, force: true }));

const ctx = (over = {}) => ({ exe: "/opt/codex/bin/codex", home, mock: { url: "http://127.0.0.1:4000" }, driver: { os: "linux" }, ...over });

describe("the Codex CLI adapter", () => {
    it("has every adapter method and says it is a command-line product that takes a mock endpoint", () => {
        expect(() => assertAdapter(codex, "codex-cli")).not.toThrow();
        expect(codex.describe()).toMatchObject({ id: "codex-cli", kind: "cli", acceptsMockEndpoint: true });
    });
    it("reads the version from the program, the number only", async () => {
        const a = createCodexCliAdapter({ run: async (file, args) => (expect([file, args]).toEqual(["/opt/codex/bin/codex", ["--version"]]), "codex-cli 0.174.0\n") });
        expect(await a.version(ctx())).toBe("0.174.0");
    });
    it("names the mock as the model provider on the responses protocol, with the background features, analytics and update check off", () => {
        const toml = configToml({ url: "http://127.0.0.1:4000", work: "/run/work" });
        expect(toml).toContain('base_url = "http://127.0.0.1:4000/v1"');
        expect(toml).toContain('wire_api = "responses"');
        expect(toml).toContain('model_provider = "mock"');
        expect(toml).toContain("check_for_update_on_startup = false");
        for (const f of QUIET_FEATURES) expect(toml).toContain(`${f} = false`);
        expect(toml).toMatch(/\[analytics\]\nenabled = false/);
        expect(toml).toContain('[projects."/run/work"]\ntrust_level = "trusted"');
    });
    it("gives the product the mock's made-up key and leaves the rest of the environment out", async () => {
        const a = createCodexCliAdapter({ env: { PATH: "/usr/bin", LANG: "C.UTF-8", HOME: "/home/person", OPENAI_API_KEY: "REAL", CODEX_HOME: "/home/person/.codex", AGENTMUX_AGENT_ID: "x", GH_TOKEN: "t" } });
        const { env } = await a.settings(ctx());
        expect(env).toMatchObject({ PATH: "/usr/bin", LANG: "C.UTF-8", HOME: home, CODEX_HOME: join(home, "codex"), MOCK_API_KEY });
        expect(Object.keys(env).filter((k) => /AGENTMUX|OPENAI|GH_TOKEN/.test(k))).toEqual([]);
        expect(JSON.stringify(env)).not.toContain("REAL");
    });
    it("writes the configuration into the run's own folder and trusts the work folder", async () => {
        const a = createCodexCliAdapter({ env: {} });
        const r = await a.settings(ctx());
        const toml = readFileSync(join(home, "codex", "config.toml"), "utf8");
        expect(toml).toContain(`[projects.${JSON.stringify(r.work)}]`);
        expect(toml).toContain("http://127.0.0.1:4000/v1");
        expect(r.firstRunQuestionsAnswered).toBe(true);
    });
    it("empties the whole folder for a fresh run, and only the work folder for the others", async () => {
        const a = createCodexCliAdapter({ env: {} });
        await a.settings(ctx());
        writeFileSync(join(home, "codex", "history.jsonl"), "x");
        writeFileSync(join(home, "work", "left-behind.txt"), "x");
        await a.settings(ctx());
        expect(existsSync(join(home, "codex", "history.jsonl"))).toBe(true);
        expect(existsSync(join(home, "work", "left-behind.txt"))).toBe(false);
        await a.settings(ctx({ fresh: true }));
        expect(existsSync(join(home, "codex", "history.jsonl"))).toBe(false);
    });
    it("starts the program in the work folder through the driver's terminal, and hangs up and quits the tree to stop", async () => {
        const a = createCodexCliAdapter({ env: {} });
        const calls = [];
        let got;
        const driver = { os: "linux", spawnPty: async (o) => ((got = o), { pid: 7, startedAt: 5, terminal: { quit: () => calls.push("hangup") } }), quit: async (pids) => calls.push(["quit", pids]) };
        const s = await a.settings(ctx({ driver }));
        const launched = await a.launch(ctx({ driver, ...s }));
        expect(got).toMatchObject({ exe: "/opt/codex/bin/codex", args: [], cwd: s.work });
        expect(a.processTree(ctx(), launched)).toEqual({ roots: [7], installPath: null, daemons: [] });
        await a.stop(ctx({ driver, tree: [7, 8] }));
        expect(calls).toEqual(["hangup", ["quit", [7, 8]]]);
    });
    it("is ready when the model's name is on the screen below the input line, not when the input line is first drawn", () => {
        const { promptReady, submit } = codex.terminal();
        const drawn = "   >_ OpenAI Codex (v0.174.0)     loading\r\n────\r\n› Ask Codex to do anything\r\n────\r\n  ? for shortcuts            ~/work";
        expect(promptReady.test(squash(drawn))).toBe(false);
        expect(promptReady.test(squash(`${drawn}\r\n  mock-model default · ~/work`))).toBe(true);
        expect(submit).toBe("\r");
    });
    it("is not installed by the harness yet, and its sessions are a later stage", async () => {
        await expect(codex.install()).rejects.toThrow(/give the path/);
        await expect(codex.session()).rejects.toThrow(/later stage/);
    });
});
