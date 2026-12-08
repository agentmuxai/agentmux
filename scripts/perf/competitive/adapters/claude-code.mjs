// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Claude Code adapter (Anthropic's command-line agent). It is started in a pseudo-terminal, as a person starts it, and talks to the
// local mock model through `ANTHROPIC_BASE_URL` with a made-up API key: no account, no network, no tokens. Claude Code is an API-key
// product here (the terms bar scripted use of a subscription login), so the key is the mock's and a real one is never read or written.
// The run's private folder holds its settings and its work folder; the environment is rebuilt from a short allow-list, so nothing of
// the person's or the agent's own session (a `CLAUDE_*` marker, an API key) reaches it.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 3, 5, 6.3.

import { execFile } from "node:child_process";
import { mkdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

/** A made-up key that is no real one: it is sent only to the loopback mock model. */
export const MOCK_API_KEY = "local-benchmark-mock-model-key";

/** What the product's environment may inherit from the harness's own; everything else is left out. */
const KEEP = ["PATH", "LANG", "LC_ALL", "TERM", "TMPDIR", "USER", "LOGNAME", "SHELL"];

/** The environment variables that turn the product's telemetry, update checks and error reports off (the three changes every product gets). */
export const QUIET_ENV = { DISABLE_TELEMETRY: "1", DISABLE_AUTOUPDATER: "1", DISABLE_ERROR_REPORTING: "1", DISABLE_BUG_COMMAND: "1", CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1" };

const run = (file, args) => new Promise((resolve, reject) => execFile(file, args, { timeout: 30000 }, (err, stdout) => (err ? reject(err) : resolve(String(stdout)))));

/**
 * `ctx` for this adapter: `{ driver, exe, home, fresh?, mock }`: the platform driver, the path of the `claude` program, the run's
 * private folder (emptied when `fresh`), and the mock model's `{ url }`. `deps.run`, `deps.fs` and `deps.env` are replaced in tests.
 */
export function createClaudeCodeAdapter(deps = {}) {
    const exec = deps.run ?? run;
    const fs = { mkdirSync, rmSync, writeFileSync, realpathSync, ...deps.fs };
    let launched = null;

    return {
        describe: () => ({ id: "claude-code", name: "Claude Code", kind: "cli", platforms: ["windows", "macos", "linux"], acceptsMockEndpoint: true, scriptable: true }),

        async locate(ctx) {
            return ctx.exe ?? null;
        },
        async install() {
            throw new Error("Claude Code is not installed by the harness yet: give the path of its `claude` program as `exe`");
        },
        async uninstall(ctx) {
            if (ctx.home) fs.rmSync(ctx.home, { recursive: true, force: true });
        },

        /** The version the program itself reports (`--version`, which starts no session). */
        async version(ctx) {
            const text = (await exec(ctx.exe, ["--version"])).trim();
            return /^(\d+(?:\.\d+)+)/.exec(text)?.[1] ?? text;
        },

        /**
         * Makes the run's folders, writes the settings that skip the first-run questions (theme, the API key and the work folder
         * trusted) and returns the environment to start with. Its work folder is empty at every run, and a fresh run also starts with
         * no history, caches or sessions. Claude Code asks its first-run questions on a screen that cannot be answered without a
         * person, so a first run measures the first launch with them already answered, and the result says so.
         */
        async settings(ctx) {
            if (ctx.fresh) fs.rmSync(ctx.home, { recursive: true, force: true });
            const config = join(ctx.home, "claude");
            const work = join(ctx.home, "work");
            fs.rmSync(work, { recursive: true, force: true });
            fs.mkdirSync(config, { recursive: true });
            fs.mkdirSync(work, { recursive: true });
            const real = fs.realpathSync(work);
            const file = join(config, ".claude.json");
            fs.writeFileSync(file, JSON.stringify({ hasCompletedOnboarding: true, theme: "dark", numStartups: 5, customApiKeyResponses: { approved: [MOCK_API_KEY.slice(-20)], rejected: [] }, projects: { [real]: { hasTrustDialogAccepted: true, allowedTools: [] } } }));
            const source = deps.env ?? process.env;
            const env = { TERM: "xterm-256color", ...Object.fromEntries(KEEP.filter((k) => source[k] != null).map((k) => [k, source[k]])), HOME: ctx.home, CLAUDE_CONFIG_DIR: config, ANTHROPIC_BASE_URL: ctx.mock.url, ANTHROPIC_API_KEY: MOCK_API_KEY, ...QUIET_ENV, ...(ctx.env ?? {}) };
            return { env, work: real, settingsFiles: [file], settingsBeforeFirstStart: true, firstRunQuestionsAnswered: true };
        },

        async launch(ctx) {
            launched = await ctx.driver.spawnPty({ exe: ctx.exe, args: [], cwd: ctx.work, env: ctx.env });
            return launched;
        },

        /** Not used for a command-line launch run: the terminal markers (see `terminal`) say when the agent took its prompt. */
        async ready() {
            return null;
        },

        processTree: (ctx, started) => ({ roots: [started.pid], installPath: ctx.installPath ?? null, daemons: [] }),

        async session() {
            throw new Error("Claude Code sessions (S1 and later) are a later stage: only launch runs exist for it yet");
        },

        /**
         * What the screen must show for each marker: `promptReady` (the header, the input box and the status line below it), the
         * prompt to type, and the reply's first and last words, from the mock.
         */
        terminal: () => ({ promptReady: /ClaudeCodev\d[\s\S]*❯[\s\S]*(?:shift\+tab|\?forshortcuts)/, prompt: "say hi\r" }),

        /** Asks the program to end (a hang-up on its terminal), then the driver asks every process of the tree to quit. */
        async stop(ctx = {}) {
            launched?.terminal.quit();
            const pids = ctx.tree?.length ? ctx.tree : launched ? [launched.pid] : [];
            if (pids.length > 0 && ctx.driver?.quit) await ctx.driver.quit(pids);
        },
    };
}

export default createClaudeCodeAdapter();
