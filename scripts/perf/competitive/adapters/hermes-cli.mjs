// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Hermes Agent adapter (Nous Research's command-line agent, MIT-licensed). It is started in a pseudo-terminal, as a person starts
// it, and talks to the local mock model through its custom provider (an OpenAI-compatible endpoint, the chat protocol) with a made-up
// key: no account, no hosted Portal, no tokens. The run's private folder holds its home and its work folder; the environment is
// rebuilt from a short allow-list, so nothing of the person's or the agent's own session (a `HERMES_*` marker, an API key) reaches it.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 3, 5, 6.3.

import { execFile } from "node:child_process";
import { mkdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

/** A made-up key that is no real one: it is sent only to the loopback mock model. */
export const MOCK_API_KEY = "local-benchmark-mock-model-key";

/** What the product's environment may inherit from the harness's own; everything else is left out. */
const KEEP = ["PATH", "LANG", "LC_ALL", "TERM", "TMPDIR", "USER", "LOGNAME", "SHELL", "LD_LIBRARY_PATH"];

const run = (file, args) => new Promise((resolve, reject) => execFile(file, args, { timeout: 30000 }, (err, stdout) => (err ? reject(err) : resolve(String(stdout)))));

/** The configuration file: the mock as the custom provider's endpoint, and nothing else. */
export function configYaml({ url }) {
    return `model:\n  default: mock-model\n  provider: custom\n  base_url: ${url}/v1\n`;
}

/** The number in `hermes --version`'s first line ("Hermes Agent v0.19.0 (2026.7.20)"). */
export const versionOf = (text) => /v(\d+(?:\.\d+)+)/.exec(String(text))?.[1] ?? String(text).trim().split("\n")[0];

/**
 * `ctx` for this adapter: `{ driver, exe, home, fresh?, mock }`: the platform driver, the path of the `hermes` program, the run's
 * private folder (emptied when `fresh`), and the mock model's `{ url }`. `deps.run`, `deps.fs`, `deps.env` and `deps.now` are replaced in tests.
 */
export function createHermesCliAdapter(deps = {}) {
    const exec = deps.run ?? run;
    const fs = { mkdirSync, rmSync, writeFileSync, realpathSync, ...deps.fs };
    const clock = deps.now ?? (() => Date.now());
    let launched = null;

    return {
        describe: () => ({ id: "hermes-cli", name: "Hermes Agent CLI", kind: "cli", platforms: ["windows", "macos", "linux"], acceptsMockEndpoint: true, scriptable: true }),

        async locate(ctx) {
            return ctx.exe ?? null;
        },
        async install() {
            throw new Error("Hermes Agent is not installed by the harness yet: give the path of its `hermes` program as `exe`");
        },
        async uninstall(ctx) {
            if (ctx.home) fs.rmSync(ctx.home, { recursive: true, force: true });
        },

        /** The version the program itself reports (`--version`, which starts no session). */
        async version(ctx) {
            return versionOf(await exec(ctx.exe, ["--version"]));
        },

        /**
         * Makes the run's folders, writes the configuration (the mock as the custom provider) and returns the environment to start
         * with. Two things are switched off that would otherwise reach out or install while the product starts: its lazy installs of
         * optional packages (the first start of a pip install runs `pip` for a speech package, which takes minutes), and its update
         * check, which asks PyPI or git unless a fresh answer is in its cache file, so a fresh "up to date" answer is written there.
         * The work folder is empty at every run, and a fresh run also starts with no history, caches or sessions.
         */
        async settings(ctx) {
            if (ctx.fresh) fs.rmSync(ctx.home, { recursive: true, force: true });
            const config = join(ctx.home, "hermes");
            const work = join(ctx.home, "work");
            fs.rmSync(work, { recursive: true, force: true });
            fs.mkdirSync(config, { recursive: true });
            fs.mkdirSync(work, { recursive: true });
            const real = fs.realpathSync(work);
            const file = join(config, "config.yaml");
            fs.writeFileSync(file, configYaml({ url: ctx.mock.url }));
            const cache = join(config, ".update_check");
            fs.writeFileSync(cache, JSON.stringify({ ts: clock() / 1000, behind: 0, rev: null, ver: await this.version(ctx) }));
            const source = deps.env ?? process.env;
            const env = { TERM: "xterm-256color", ...Object.fromEntries(KEEP.filter((k) => source[k] != null).map((k) => [k, source[k]])), HOME: ctx.home, HERMES_HOME: config, HERMES_DISABLE_LAZY_INSTALLS: "1", OPENAI_API_KEY: MOCK_API_KEY, ...(ctx.env ?? {}) };
            return { env, work: real, settingsFiles: [file, cache], settingsBeforeFirstStart: true, firstRunQuestionsAnswered: true };
        },

        async launch(ctx) {
            launched = await ctx.driver.spawnPty({ exe: ctx.exe, args: ["--cli"], cwd: ctx.work, env: ctx.env });
            return launched;
        },

        /** Not used for a command-line launch run: the terminal markers (see `terminal`) say when the agent took its prompt. */
        async ready() {
            return null;
        },

        processTree: (ctx, started) => ({ roots: [started.pid], installPath: ctx.installPath ?? null, daemons: [] }),

        async session() {
            throw new Error("Hermes Agent sessions (S1 and later) are a later stage: only launch runs exist for it yet");
        },

        /**
         * What the screen must show for each marker: `promptReady` (the welcome banner, the status line with the model's name, and
         * then the input box, which is drawn last and only then reads what is typed: text typed before it is shown but never sent),
         * the prompt to type, and the key that sends it a moment later.
         */
        terminal: () => ({ promptReady: /WelcometoHermesAgent[\s\S]*mock-model[\s\S]*ctx[\s\S]*❯/, prompt: "say hi", submit: "\r", submitAfterMs: 300 }),

        /** Asks the program to end (a hang-up on its terminal), then the driver asks every process of the tree to quit. */
        async stop(ctx = {}) {
            launched?.terminal.quit();
            const pids = ctx.tree?.length ? ctx.tree : launched ? [launched.pid] : [];
            if (pids.length > 0 && ctx.driver?.quit) await ctx.driver.quit(pids);
        },
    };
}

export default createHermesCliAdapter();
