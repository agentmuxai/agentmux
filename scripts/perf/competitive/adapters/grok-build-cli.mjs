// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Grok Build CLI adapter (the `grok` terminal agent of xAI's Grok Build; Apache-2.0 source). It is started in a pseudo-terminal, as a
// person starts it, and talks to the local mock model through a custom model of its own configuration file (an OpenAI-compatible
// endpoint, the chat protocol) with a made-up key: no account, no tokens. The run's private folder holds its home and its work folder;
// the environment is rebuilt from a short allow-list.
//
// BUILT FROM ITS PUBLISHED DOCUMENTATION AND NEVER RUN: the product's terms are unread (`products.json` says `unread`, so the terms
// gate refuses every run), and the program was not even installed. What the documentation does not say is marked "unverified" below
// and is what the first permitted run has to settle: the text of the first screen, whether a custom model starts without a sign-in,
// and whether it asks to trust the work folder.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 3, 5, 6.3, 7.

import { execFile } from "node:child_process";
import { mkdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

/** A made-up key that is no real one: it is sent only to the loopback mock model. */
export const MOCK_API_KEY = "local-benchmark-mock-model-key";

/** What the product's environment may inherit from the harness's own; everything else is left out. */
const KEEP = ["PATH", "LANG", "LC_ALL", "TERM", "TMPDIR", "USER", "LOGNAME", "SHELL", "LD_LIBRARY_PATH"];

/** The label the mock model has in the product's model picker (the `name` key of its custom model). */
export const MODEL_LABEL = "Mock";

const run = (file, args) => new Promise((resolve, reject) => execFile(file, args, { timeout: 30000 }, (err, stdout) => (err ? reject(err) : resolve(String(stdout)))));

/**
 * The configuration file: the mock as the default model (`[model.<id>]` with `base_url`, `env_key` and `api_backend`, and the
 * `[models]` default), the check for updates and the startup tips off. The documentation names no telemetry switch (unverified:
 * the first permitted run measures what the program sends).
 */
export function configToml({ url }) {
    return [
        "[models]",
        'default = "mock"',
        "[model.mock]",
        'model = "mock-model"',
        `name = ${JSON.stringify(MODEL_LABEL)}`,
        `base_url = ${JSON.stringify(`${url}/v1`)}`,
        'env_key = "MOCK_API_KEY"',
        'api_backend = "chat_completions"',
        "[cli]",
        "auto_update = false",
        "show_tips = false",
        "",
    ].join("\n");
}

/** The number in `grok --version`'s output (unverified: the format is not documented). */
export const versionOf = (text) => /(\d+\.\d+(?:\.\d+)*)/.exec(String(text))?.[1] ?? String(text).trim().split("\n")[0];

/**
 * `ctx` for this adapter: `{ driver, exe, home, fresh?, mock }`: the platform driver, the path of the `grok` program, the run's
 * private folder (emptied when `fresh`), and the mock model's `{ url }`. `deps.run`, `deps.fs` and `deps.env` are replaced in tests.
 */
export function createGrokBuildCliAdapter(deps = {}) {
    const exec = deps.run ?? run;
    const fs = { mkdirSync, rmSync, writeFileSync, realpathSync, ...deps.fs };
    let launched = null;

    return {
        describe: () => ({ id: "grok-build-cli", name: "Grok Build CLI", kind: "cli", platforms: ["windows", "macos", "linux"], acceptsMockEndpoint: true, scriptable: true }),

        async locate(ctx) {
            return ctx.exe ?? null;
        },
        async install() {
            throw new Error("Grok Build is not installed by the harness: give the path of its `grok` program as `exe`");
        },
        async uninstall(ctx) {
            if (ctx.home) fs.rmSync(ctx.home, { recursive: true, force: true });
        },

        /** The version the program itself reports (`--version`, which starts no session). */
        async version(ctx) {
            return versionOf(await exec(ctx.exe, ["--version"]));
        },

        /**
         * Makes the run's folders, writes the configuration (the mock as the default model) into the product's own home (`GROK_HOME`)
         * and returns the environment to start with: the mock's key, the updater switched off, no crash report. The work folder is
         * empty at every run, and a fresh run also starts with no history, caches or sessions. Unverified: with only a custom model
         * the product may still ask for a sign-in at its first start, which a person would have to answer; so `firstRunQuestionsAnswered` is false until a permitted run shows otherwise.
         */
        async settings(ctx) {
            if (ctx.fresh) fs.rmSync(ctx.home, { recursive: true, force: true });
            const config = join(ctx.home, "grok");
            const work = join(ctx.home, "work");
            fs.rmSync(work, { recursive: true, force: true });
            fs.mkdirSync(config, { recursive: true });
            fs.mkdirSync(work, { recursive: true });
            const real = fs.realpathSync(work);
            const file = join(config, "config.toml");
            fs.writeFileSync(file, configToml({ url: ctx.mock.url }));
            const source = deps.env ?? process.env;
            const env = { TERM: "xterm-256color", ...Object.fromEntries(KEEP.filter((k) => source[k] != null).map((k) => [k, source[k]])), HOME: ctx.home, GROK_HOME: config, GROK_DISABLE_AUTOUPDATER: "1", GROK_CRASH_HANDLER: "0", MOCK_API_KEY, ...(ctx.env ?? {}) };
            return { env, work: real, settingsFiles: [file], settingsBeforeFirstStart: true, firstRunQuestionsAnswered: false };
        },

        async launch(ctx) {
            launched = await ctx.driver.spawnPty({ exe: ctx.exe, args: ["--no-auto-update"], cwd: ctx.work, env: ctx.env });
            return launched;
        },

        /** Not used for a command-line launch run: the terminal markers (see `terminal`) say when the agent took its prompt. */
        async ready() {
            return null;
        },

        processTree: (ctx, started) => ({ roots: [started.pid], installPath: ctx.installPath ?? null, daemons: [] }),

        async session() {
            throw new Error("Grok Build sessions (S1 and later) are a later stage: only launch runs exist for it yet");
        },

        /**
         * What the screen must show for each marker. Unverified: no page shows the first screen's text, so `promptReady` is the
         * mock's label from the model picker, which a screen with the default model chosen should show; the first permitted run
         * replaces it with what the screen really draws. A wrong guess makes the run invalid (the marker is not reached), never wrong.
         */
        terminal: () => ({ promptReady: new RegExp(MODEL_LABEL), prompt: "say hi", submit: "\r", submitAfterMs: 300 }),

        /** Asks the program to end (a hang-up on its terminal), then the driver asks every process of the tree to quit. */
        async stop(ctx = {}) {
            launched?.terminal.quit();
            const pids = ctx.tree?.length ? ctx.tree : launched ? [launched.pid] : [];
            if (pids.length > 0 && ctx.driver?.quit) await ctx.driver.quit(pids);
        },
    };
}

export default createGrokBuildCliAdapter();
