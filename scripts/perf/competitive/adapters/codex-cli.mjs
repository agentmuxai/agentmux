// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Codex CLI adapter (OpenAI's command-line agent). It is started in a pseudo-terminal, as a person starts it, and talks to the local
// mock model through a model provider of its own configuration file (the responses protocol) with a made-up key: no account, no network,
// no tokens. The run's private folder holds its configuration and its work folder; the environment is rebuilt from a short allow-list,
// so nothing of the person's or the agent's own session (a `CODEX_*` marker, an API key) reaches it.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 3, 5, 6.3.

import { execFile } from "node:child_process";
import { mkdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

/** A made-up key that is no real one: it is sent only to the loopback mock model. */
export const MOCK_API_KEY = "local-benchmark-mock-model-key";

/** What the product's environment may inherit from the harness's own; everything else is left out. */
const KEEP = ["PATH", "LANG", "LC_ALL", "TERM", "TMPDIR", "USER", "LOGNAME", "SHELL"];

/**
 * Features that start background work of their own (a daemon that outlives the terminal, a plugin catalogue fetched with git, browser
 * and computer control) and so would add processes and network traffic to a launch that only asks for a prompt.
 */
export const QUIET_FEATURES = ["plugins", "apps", "daemon_auto_start", "browser_use", "browser_use_external", "computer_use"];

const run = (file, args) => new Promise((resolve, reject) => execFile(file, args, { timeout: 30000 }, (err, stdout) => (err ? reject(err) : resolve(String(stdout)))));

/** The configuration file: the mock as the model provider, the quiet features off, no analytics, feedback or update check, the work folder trusted. */
export function configToml({ url, work }) {
    return [
        'model = "mock-model"',
        'model_provider = "mock"',
        "check_for_update_on_startup = false",
        "[features]",
        ...QUIET_FEATURES.map((f) => `${f} = false`),
        "[analytics]",
        "enabled = false",
        "[feedback]",
        "enabled = false",
        "[model_providers.mock]",
        'name = "Mock"',
        `base_url = ${JSON.stringify(`${url}/v1`)}`,
        'env_key = "MOCK_API_KEY"',
        'wire_api = "responses"',
        `[projects.${JSON.stringify(work)}]`,
        'trust_level = "trusted"',
        "",
    ].join("\n");
}

/**
 * `ctx` for this adapter: `{ driver, exe, home, fresh?, mock }`: the platform driver, the path of the `codex` program, the run's
 * private folder (emptied when `fresh`), and the mock model's `{ url }`. `deps.run`, `deps.fs` and `deps.env` are replaced in tests.
 */
export function createCodexCliAdapter(deps = {}) {
    const exec = deps.run ?? run;
    const fs = { mkdirSync, rmSync, writeFileSync, realpathSync, ...deps.fs };
    let launched = null;

    return {
        describe: () => ({ id: "codex-cli", name: "Codex CLI", kind: "cli", platforms: ["windows", "macos", "linux"], acceptsMockEndpoint: true, scriptable: true }),

        async locate(ctx) {
            return ctx.exe ?? null;
        },
        async install() {
            throw new Error("Codex CLI is not installed by the harness yet: give the path of its `codex` program as `exe`");
        },
        async uninstall(ctx) {
            if (ctx.home) fs.rmSync(ctx.home, { recursive: true, force: true });
        },

        /** The version the program itself reports (`--version`, which starts no session). */
        async version(ctx) {
            const text = (await exec(ctx.exe, ["--version"])).trim();
            return /(\d+(?:\.\d+)+)/.exec(text)?.[1] ?? text;
        },

        /**
         * Makes the run's folders, writes the configuration (the mock as the provider, the work folder trusted) and returns the
         * environment to start with. The work folder is empty at every run, and a fresh run also starts with no history, caches or
         * sessions. The model is named `mock-model`, which the product does not know: it says so in a footer note and uses fallback
         * metadata; a model it knows would first show a "try the new model" question that cannot be answered without a person.
         */
        async settings(ctx) {
            if (ctx.fresh) fs.rmSync(ctx.home, { recursive: true, force: true });
            const config = join(ctx.home, "codex");
            const work = join(ctx.home, "work");
            fs.rmSync(work, { recursive: true, force: true });
            fs.mkdirSync(config, { recursive: true });
            fs.mkdirSync(work, { recursive: true });
            const real = fs.realpathSync(work);
            const file = join(config, "config.toml");
            fs.writeFileSync(file, configToml({ url: ctx.mock.url, work: real }));
            const source = deps.env ?? process.env;
            const env = { TERM: "xterm-256color", ...Object.fromEntries(KEEP.filter((k) => source[k] != null).map((k) => [k, source[k]])), HOME: ctx.home, CODEX_HOME: config, MOCK_API_KEY, ...(ctx.env ?? {}) };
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
            throw new Error("Codex CLI sessions (S1 and later) are a later stage: only launch runs exist for it yet");
        },

        /**
         * What the screen must show for each marker: `promptReady` (the header, the input line, and the model's name in the line below it: the input line is drawn about a second and a half before the session behind it has started, and the model's name appears when it has), the
         * prompt to type, and the key that sends it, a moment later (a return that follows the text at once is read as part of a paste
         * and starts a new line instead of sending it).
         */
        terminal: () => ({ promptReady: /OpenAICodex[\s\S]*Askcodextodoanything[\s\S]*mock-modeldefault/i, prompt: "say hi", submit: "\r", submitAfterMs: 300 }),

        /** Asks the program to end (a hang-up on its terminal), then the driver asks every process of the tree to quit. */
        async stop(ctx = {}) {
            launched?.terminal.quit();
            const pids = ctx.tree?.length ? ctx.tree : launched ? [launched.pid] : [];
            if (pids.length > 0 && ctx.driver?.quit) await ctx.driver.quit(pids);
        },
    };
}

export default createCodexCliAdapter();
