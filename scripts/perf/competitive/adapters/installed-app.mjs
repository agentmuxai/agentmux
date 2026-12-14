// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The shared body of the adapters for desktop apps that a person installs and the harness only finds, starts and measures (Emdash,
// Warp): find the program, read its version, start it with the person's environment (plus switches that turn its telemetry off),
// count the program and everything it starts, and end the whole tree. Each product's file says what is particular to it: where its
// installer puts it, the name of its program inside a macOS app, the environment switches it honours, and what a person answers by hand
// before the lab. No model is involved at this stage, so there is no mock endpoint; sessions and the agent-ready marker are later stages.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 2, 3, 4.2.

import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, join, win32 } from "node:path";
import process from "node:process";

/** The folder of a program path, whichever kind of path it is (a Windows path has backslashes). */
export const dirOf = (p) => (p.includes("\\") ? win32.dirname(p) : dirname(p));

const run = (file, args) => new Promise((resolve, reject) => execFile(file, args, { timeout: 30000, windowsHide: true }, (err, stdout) => (err ? reject(err) : resolve(String(stdout)))));

/** Where a per-user install on Windows puts the program, then a machine-wide one (`spec.windows` is `{ folder, program }`). */
export function windowsCandidatesFor(spec, env) {
    const { folder, program } = spec.windows;
    return [env.LOCALAPPDATA && win32.join(env.LOCALAPPDATA, "Programs", folder, program), env.ProgramFiles && win32.join(env.ProgramFiles, folder, program)].filter(Boolean);
}

/** The program inside a macOS app folder. */
export const macProgramFor = (spec, app) => join(app, "Contents", "MacOS", spec.macProgram);

/**
 * `spec`: `{ id, name, windows: { folder, program }, macProgram, env? }`, where `env` holds the switches that turn the product's
 * telemetry off. `ctx` for the adapter: `{ driver, exe?, home?, version? }`: the platform driver; `exe`, the program (a Windows `.exe`, a
 * macOS `.app` folder, a Linux AppImage) when it is not where the installer puts it; `version`, the number to record when the program
 * cannot say it. `deps.run`, `deps.exists` and `deps.env` are replaced in tests.
 */
export function createInstalledAppAdapter(spec, deps = {}) {
    const exec = deps.run ?? run;
    const exists = deps.exists ?? existsSync;
    const baseEnv = () => deps.env ?? process.env;
    const notInstalled = `${spec.name} is not installed (not in the installer's folder, and no \`exe\` given)`;
    let launched = null;
    let found = null;

    const where = async (ctx) => {
        if (found && !ctx.exe) return found;
        if (ctx.exe) return (found = ctx.exe.endsWith(".app") ? macProgramFor(spec, ctx.exe) : ctx.exe);
        if (ctx.driver?.os === "windows") return (found = windowsCandidatesFor(spec, baseEnv()).find((p) => exists(p)) ?? null);
        return (found = null);
    };

    return {
        describe: () => ({ id: spec.id, name: spec.name, kind: "desktop", platforms: ["windows", "macos", "linux"], acceptsMockEndpoint: true, scriptable: false, agentReadyMarker: false }),

        async locate(ctx) {
            const exe = await where(ctx);
            return exe ? { exe } : null;
        },
        async install() {
            throw new Error(`${spec.name} is installed by a person (its installer, the DMG or the AppImage): the harness only finds it`);
        },
        async uninstall() {},

        /** The version the program file reports on Windows (its product version), else the one given as `version`. */
        async version(ctx) {
            if (ctx.version) return ctx.version;
            const exe = await where(ctx);
            if (!exe) throw new Error(notInstalled);
            if (ctx.driver?.os !== "windows") throw new Error(`give the ${spec.name} version as \`version\`: the program cannot say it without starting`);
            const out = await exec("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", `(Get-Item -LiteralPath '${exe.replace(/'/g, "''")}').VersionInfo.ProductVersion`]);
            return out.trim();
        },

        /**
         * The environment to start with: the person's own, plus the product's telemetry switches. The product keeps its profile in the
         * machine's own folder (a packaged build cannot be pointed elsewhere here without losing the answered onboarding), so the host is
         * restored to a clean snapshot after the lab, and the onboarding is answered once by hand beforehand (a first run is then not
         * measured, and the result says so).
         */
        async settings(ctx) {
            const exe = await where(ctx);
            if (!exe) throw new Error(notInstalled);
            return { env: { ...baseEnv(), ...(ctx.env ?? {}), ...(spec.env ?? {}) }, settingsFiles: [], settingsBeforeFirstStart: false, firstRunQuestionsAnswered: false };
        },

        async launch(ctx) {
            const exe = await where(ctx);
            launched = await ctx.driver.spawn({ exe, args: ctx.args ?? [], env: ctx.env, cwd: ctx.cwd ?? dirOf(exe) });
            return launched;
        },

        /** The agent-ready marker needs a session in the app: a later stage. */
        async ready() {
            return null;
        },

        /** The program is the root; what it starts is its descendants, and the install folder names the ones that detach. */
        processTree(ctx, started) {
            return { roots: started ? [started.pid] : [], installPath: found ? [dirOf(found)] : (ctx.installPath ?? null), daemons: ctx.daemons ?? [] };
        },

        async session() {
            throw new Error(`${spec.name} sessions (S1 and later) are a later stage: only launch and idle runs exist for it yet`);
        },

        /** Asks the app's window to close and waits for the tree to leave (with the window closed it may stay in the tray, so the tree is ended). */
        async stop(ctx = {}) {
            const pids = ctx.tree?.length ? ctx.tree : launched ? [launched.pid] : [];
            if (pids.length > 0 && ctx.driver?.quit) await ctx.driver.quit(pids);
        },
    };
}
