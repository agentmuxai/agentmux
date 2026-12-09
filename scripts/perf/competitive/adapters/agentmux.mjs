// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The AgentMux adapter: a production build (the folder `task package` makes), run from its own folder with a private data
// folder, telemetry off and auto-update off. It measures launch (first window, first content, first echoed input) and the
// memory of the tree with no agent started. The agent-ready marker and the agent sessions need the local mock model and a way
// to type into the product's input, which come in a later stage: until then `ready` reports "not reached" and `session` refuses.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 3, 4, 6.4.

import { execFile } from "node:child_process";
import { existsSync, mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { buildInstanceEnv } from "../../memory-lab/lib/instanceenv.mjs";
import { writeSettings } from "../../memory-lab/lib/settings.mjs";

/** The settings that turn telemetry and background update checks off; the three changes every product gets (spec section 3). */
export const QUIET_SETTINGS = { "telemetry:enabled": false, "update:auto": false, "update:autodownload": false };

/** The executable inside the folder `task package` made, by operating system. */
export function launcherIn(dir, os, exists = existsSync) {
    if (os === "windows") return join(dir, "agentmux.exe");
    if (os === "macos") {
        const inBundle = (app) => join(app, "Contents", "MacOS", "agentmux-launcher");
        if (dir.endsWith(".app")) return inBundle(dir);
        return exists(join(dir, "AgentMux.app")) ? inBundle(join(dir, "AgentMux.app")) : join(dir, "agentmux-launcher");
    }
    return exists(join(dir, "agentmux.sh")) ? join(dir, "agentmux.sh") : join(dir, "agentmux");
}

const run = (file, args) =>
    new Promise((resolve, reject) => execFile(file, args, { timeout: 30000, windowsHide: true }, (err, stdout) => (err ? reject(err) : resolve(String(stdout)))));

/**
 * `ctx` for this adapter: `{ driver, portable, home, env? }`: the platform driver, the folder of the build, the run's private
 * data folder (made empty here when `fresh` is set), and extra environment. `deps.run` and `deps.fs` are replaced in tests.
 */
export function createAgentMuxAdapter(deps = {}) {
    const exec = deps.run ?? run;
    const fs = { existsSync, mkdirSync, rmSync, writeSettings, ...deps.fs };
    let launched = null;
    let driver = null;

    return {
        describe: () => ({ id: "agentmux", name: "AgentMux", kind: "desktop", platforms: ["windows", "macos", "linux"], acceptsMockEndpoint: true, scriptable: false, agentReadyMarker: false }),

        async locate(ctx) {
            return ctx.portable && fs.existsSync(launcherIn(ctx.portable, ctx.driver.os, fs.existsSync)) ? ctx.portable : null;
        },
        async install() {
            throw new Error("AgentMux is not installed by the harness: give the folder of a production build (task package) as `portable`");
        },
        async uninstall(ctx) {
            if (ctx.home) fs.rmSync(ctx.home, { recursive: true, force: true });
        },

        /** The version the build itself reports (`--version`, which starts nothing). */
        async version(ctx) {
            return (await exec(launcherIn(ctx.portable, ctx.driver.os, fs.existsSync), ["--version"])).trim();
        },

        /**
         * Writes the quiet settings into the run's data folder and returns the environment to start with. A data folder that has
         * never run has no settings folder of this build's channel yet, so a first run starts with the defaults; the result says so.
         */
        async settings(ctx) {
            if (ctx.fresh) fs.rmSync(ctx.home, { recursive: true, force: true });
            fs.mkdirSync(ctx.home, { recursive: true });
            const files = fs.writeSettings(ctx.home, QUIET_SETTINGS);
            const built = buildInstanceEnv(deps.shellEnv ?? process.env, { AGENTMUX_HOME_OVERRIDE: ctx.home }, ctx.env ?? {});
            return { env: built.env, settingsFiles: files, settingsBeforeFirstStart: !ctx.fresh, envRecord: built.record };
        },

        async launch(ctx) {
            driver = ctx.driver;
            launched = await driver.spawn({ exe: launcherIn(ctx.portable, driver.os, fs.existsSync), env: ctx.env, cwd: ctx.portable });
            return launched;
        },

        /** The agent-ready marker needs the mock model; until it is built the marker is not reached. */
        async ready(ctx) {
            if (!ctx.mock) return null;
            throw new Error("the AgentMux agent-ready detector is not built yet");
        },

        processTree: (ctx, started) => ({ roots: [started.pid], installPath: ctx.portable, daemons: ["agentmux-srv"] }),

        async session() {
            throw new Error("AgentMux sessions need the local mock model and a way to type into the input: a later stage");
        },

        /** Asks the windows of the whole tree to close when the driver can (the launcher itself may own none); the runner ends whatever is left. */
        async stop(ctx = {}) {
            const pids = ctx.tree?.length ? ctx.tree : launched ? [launched.pid] : [];
            if (pids.length > 0 && driver?.quit) await driver.quit(pids);
        },
    };
}

export default createAgentMuxAdapter();
