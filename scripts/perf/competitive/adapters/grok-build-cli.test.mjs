// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { assertAdapter } from "../core/adapter.mjs";
import { gate, loadProducts } from "../core/config.mjs";
import grok, { configToml, createGrokBuildCliAdapter, MOCK_API_KEY, MODEL_LABEL, versionOf } from "./grok-build-cli.mjs";

let home;
beforeEach(() => {
    home = mkdtempSync(join(tmpdir(), "gk-adapter-"));
});
afterEach(() => rmSync(home, { recursive: true, force: true }));

const ctx = (over = {}) => ({ exe: "/opt/grok/bin/grok", home, mock: { url: "http://127.0.0.1:4000" }, driver: { os: "linux" }, ...over });

describe("the Grok Build CLI adapter (built from the documentation, never run)", () => {
    it("has every adapter method and says it is a command-line product that takes a mock endpoint", () => {
        expect(() => assertAdapter(grok, "grok-build-cli")).not.toThrow();
        expect(grok.describe()).toMatchObject({ id: "grok-build-cli", kind: "cli", acceptsMockEndpoint: true });
    });
    it("is refused by the terms gate until a person has read the product's terms", () => {
        const product = loadProducts().find((p) => p.id === "grok-build-cli");
        expect(product.adapter).toBe("grok-build-cli");
        expect(() => gate(product, "run")).toThrow();
    });
    it("names the mock as the default model, on the chat protocol, with the updater and tips off", () => {
        const toml = configToml({ url: "http://127.0.0.1:4000" });
        expect(toml).toContain('[models]\ndefault = "mock"');
        expect(toml).toContain('base_url = "http://127.0.0.1:4000/v1"');
        expect(toml).toContain('env_key = "MOCK_API_KEY"');
        expect(toml).toContain('api_backend = "chat_completions"');
        expect(toml).toContain(`name = "${MODEL_LABEL}"`);
        expect(toml).toMatch(/\[cli\]\nauto_update = false\nshow_tips = false/);
    });
    it("reads the version number out of whatever the program prints", async () => {
        expect(versionOf("grok 2.0.9")).toBe("2.0.9");
        expect(versionOf("xai-grok-pager 2.0.9 (abc123)")).toBe("2.0.9");
        const a = createGrokBuildCliAdapter({ run: async (file, args) => (expect([file, args]).toEqual(["/opt/grok/bin/grok", ["--version"]]), "grok 2.0.9\n") });
        expect(await a.version(ctx())).toBe("2.0.9");
    });
    it("gives the product the mock's made-up key and its own home, and leaves the rest of the environment out", async () => {
        const a = createGrokBuildCliAdapter({ env: { PATH: "/usr/bin", LANG: "C.UTF-8", HOME: "/home/person", XAI_API_KEY: "REAL", GROK_HOME: "/home/person/.grok", AGENTMUX_AGENT_ID: "x", GH_TOKEN: "t" } });
        const { env } = await a.settings(ctx());
        expect(env).toMatchObject({ PATH: "/usr/bin", HOME: home, GROK_HOME: join(home, "grok"), GROK_DISABLE_AUTOUPDATER: "1", GROK_CRASH_HANDLER: "0", MOCK_API_KEY });
        expect(Object.keys(env).filter((k) => /AGENTMUX|XAI|GH_TOKEN/.test(k))).toEqual([]);
        expect(JSON.stringify(env)).not.toContain("REAL");
    });
    it("writes its configuration into the run's own folder, and does not claim the first-run questions are answered", async () => {
        const r = await createGrokBuildCliAdapter({ env: {} }).settings(ctx());
        expect(readFileSync(join(home, "grok", "config.toml"), "utf8")).toContain("http://127.0.0.1:4000/v1");
        expect(r.firstRunQuestionsAnswered).toBe(false);
    });
    it("empties the whole folder for a fresh run, and only the work folder for the others", async () => {
        const a = createGrokBuildCliAdapter({ env: {} });
        await a.settings(ctx());
        writeFileSync(join(home, "grok", "history"), "x");
        writeFileSync(join(home, "work", "left-behind.txt"), "x");
        await a.settings(ctx());
        expect(existsSync(join(home, "grok", "history"))).toBe(true);
        expect(existsSync(join(home, "work", "left-behind.txt"))).toBe(false);
        await a.settings(ctx({ fresh: true }));
        expect(existsSync(join(home, "grok", "history"))).toBe(false);
    });
    it("starts the program in the work folder through the driver's terminal with its updater off, and hangs up and quits the tree to stop", async () => {
        const a = createGrokBuildCliAdapter({ env: {} });
        const calls = [];
        let got;
        const driver = { os: "linux", spawnPty: async (o) => ((got = o), { pid: 7, startedAt: 5, terminal: { quit: () => calls.push("hangup") } }), quit: async (pids) => calls.push(["quit", pids]) };
        const s = await a.settings(ctx({ driver }));
        const launched = await a.launch(ctx({ driver, ...s }));
        expect(got).toMatchObject({ exe: "/opt/grok/bin/grok", args: ["--no-auto-update"], cwd: s.work });
        expect(a.processTree(ctx(), launched)).toEqual({ roots: [7], installPath: null, daemons: [] });
        await a.stop(ctx({ driver, tree: [7, 8] }));
        expect(calls).toEqual(["hangup", ["quit", [7, 8]]]);
    });
    it("is not installed by the harness, and its sessions are a later stage", async () => {
        await expect(grok.install()).rejects.toThrow(/give the path/);
        await expect(grok.session()).rejects.toThrow(/later stage/);
    });
});
