// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { assertAdapter } from "../core/adapter.mjs";
import { squash } from "../core/terminal.mjs";
import claudeCode, { createClaudeCodeAdapter, MOCK_API_KEY, QUIET_ENV } from "./claude-code.mjs";

let home;
beforeEach(() => {
    home = mkdtempSync(join(tmpdir(), "cc-adapter-"));
});
afterEach(() => rmSync(home, { recursive: true, force: true }));

const ctx = (over = {}) => ({ exe: "/opt/claude/bin/claude", home, mock: { url: "http://127.0.0.1:4000" }, driver: { os: "linux" }, ...over });

describe("the Claude Code adapter", () => {
    it("has every adapter method and says it is a command-line product that takes a mock endpoint", () => {
        expect(() => assertAdapter(claudeCode, "claude-code")).not.toThrow();
        expect(claudeCode.describe()).toMatchObject({ id: "claude-code", kind: "cli", acceptsMockEndpoint: true });
    });
    it("reads the version from the program, the number only", async () => {
        const a = createClaudeCodeAdapter({ run: async (file, args) => (expect([file, args]).toEqual(["/opt/claude/bin/claude", ["--version"]]), "2.1.337 (Claude Code)\n") });
        expect(await a.version(ctx())).toBe("2.1.337");
    });
    it("points the product at the mock with a made-up key, turns its telemetry and update checks off, and leaves out the rest of the environment", async () => {
        const a = createClaudeCodeAdapter({ env: { PATH: "/usr/bin", LANG: "C.UTF-8", HOME: "/home/person", ANTHROPIC_API_KEY: "sk-ant-REAL", CLAUDE_CODE_CHILD_SESSION: "1", AGENTMUX_AGENT_ID: "x", GH_TOKEN: "t" } });
        const { env } = await a.settings(ctx());
        expect(env).toMatchObject({ PATH: "/usr/bin", LANG: "C.UTF-8", HOME: home, ANTHROPIC_BASE_URL: "http://127.0.0.1:4000", ANTHROPIC_API_KEY: MOCK_API_KEY, CLAUDE_CONFIG_DIR: join(home, "claude"), ...QUIET_ENV });
        expect(Object.keys(env).filter((k) => /AGENTMUX|CHILD_SESSION|GH_TOKEN/.test(k))).toEqual([]);
        expect(JSON.stringify(env)).not.toContain("REAL");
    });
    it("writes the settings that answer the first-run questions: onboarding done, the mock's key approved, the work folder trusted", async () => {
        const a = createClaudeCodeAdapter({ env: {} });
        const r = await a.settings(ctx());
        const cfg = JSON.parse(readFileSync(join(home, "claude", ".claude.json"), "utf8"));
        expect(cfg).toMatchObject({ hasCompletedOnboarding: true, customApiKeyResponses: { approved: [MOCK_API_KEY.slice(-20)] } });
        expect(Object.keys(cfg.projects)).toEqual([r.work]);
        expect(cfg.projects[r.work].hasTrustDialogAccepted).toBe(true);
        expect(r.firstRunQuestionsAnswered).toBe(true);
    });
    it("empties the whole folder for a fresh run, and only the work folder for the others", async () => {
        const a = createClaudeCodeAdapter({ env: {} });
        await a.settings(ctx());
        writeFileSync(join(home, "claude", "history.jsonl"), "x");
        writeFileSync(join(home, "work", "left-behind.txt"), "x");
        await a.settings(ctx());
        expect(existsSync(join(home, "claude", "history.jsonl"))).toBe(true);
        expect(existsSync(join(home, "work", "left-behind.txt"))).toBe(false);
        await a.settings(ctx({ fresh: true }));
        expect(existsSync(join(home, "claude", "history.jsonl"))).toBe(false);
    });
    it("starts the program in the work folder through the driver's terminal, with the environment it built", async () => {
        const a = createClaudeCodeAdapter({ env: {} });
        let got;
        const driver = { os: "linux", spawnPty: async (o) => ((got = o), { pid: 7, startedAt: 5, terminal: { quit() {} } }) };
        const s = await a.settings(ctx({ driver }));
        const launched = await a.launch(ctx({ driver, ...s }));
        expect(got).toMatchObject({ exe: "/opt/claude/bin/claude", args: [], cwd: s.work });
        expect(got.env.ANTHROPIC_BASE_URL).toBe("http://127.0.0.1:4000");
        expect(a.processTree(ctx(), launched)).toEqual({ roots: [7], installPath: null, daemons: [] });
    });
    it("hangs up the terminal and asks the whole tree to quit", async () => {
        const a = createClaudeCodeAdapter({ env: {} });
        const calls = [];
        const driver = { os: "linux", spawnPty: async () => ({ pid: 7, startedAt: 5, terminal: { quit: () => calls.push("hangup") } }), quit: async (pids) => calls.push(["quit", pids]) };
        const s = await a.settings(ctx({ driver }));
        await a.launch(ctx({ driver, ...s }));
        await a.stop(ctx({ driver, tree: [7, 8] }));
        expect(calls).toEqual(["hangup", ["quit", [7, 8]]]);
    });
    it("recognises the prompt on the screen Claude Code 2.1 draws, and not the questions it asks before it", () => {
        const { promptReady } = claudeCode.terminal();
        const screen = "\u001b[?25l ▐▛███▛█   Claude Code v2.1.321\r\n▝▜██████▀  Opus 5.5 · API Usage Billing\r\n ▝▝   ▝▝   /tmp/x\r\n\u001b[1m─────\u001b[22m\r\n❯ \r\n─────\r\n  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents";
        expect(promptReady.test(squash(screen))).toBe(true);
        expect(promptReady.test(squash("Detected a custom API key\r\nDo you want to use this API key?\r\n  1. Yes\r\n❯ 2. No (recommended)"))).toBe(false);
        expect(promptReady.test(squash("Claude Code v2.1.321 starting"))).toBe(false);
    });
    it("is not installed by the harness yet, and its sessions are a later stage", async () => {
        await expect(claudeCode.install()).rejects.toThrow(/give the path/);
        await expect(claudeCode.session()).rejects.toThrow(/later stage/);
    });
});
