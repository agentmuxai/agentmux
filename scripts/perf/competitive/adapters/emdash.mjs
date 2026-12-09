// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Emdash adapter (an open-source Electron desktop app that runs coding agents in parallel, in separate work trees). It is compared
// like with like against AgentMux's window: first window, first content, first echoed input, and the memory of the whole tree with no
// agent started. No model is involved at this stage, so there is no mock endpoint; sessions are a later stage.
//
// What its source says (read 2026-12-09, not run): a per-user installer puts `Emdash.exe` in `%LOCALAPPDATA%\Programs\Emdash` (the
// builder's default, to be checked on the host); its profile is `%APPDATA%\emdash`; the first start shows an onboarding (a GitHub
// sign-in step that can be skipped, then a welcome screen with a button), which a person answers once before the lab and which then
// does not return; telemetry goes off with `TELEMETRY_ENABLED=false`; a packaged build checks for an update 30 seconds after the
// start and cannot be told not to; it takes a single-instance lock and, with its window closed, may stay in the tray, so the run ends
// the whole tree. The main program starts a dozen worker processes of its own executable, which the descendant rule counts.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 2, 3, 4.2.

import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, join, win32 } from "node:path";

/** The folder of a program path, whichever kind of path it is (a Windows path has backslashes). */
const dirOf = (p) => (p.includes("\\") ? win32.dirname(p) : dirname(p));

const run = (file, args) => new Promise((resolve, reject) => execFile(file, args, { timeout: 30000, windowsHide: true }, (err, stdout) => (err ? reject(err) : resolve(String(stdout)))));

/** Where a per-user install on Windows puts the program, then a machine-wide one; the first that exists is used. */
export function windowsCandidates(env) {
    return [env.LOCALAPPDATA && win32.join(env.LOCALAPPDATA, "Programs", "Emdash", "Emdash.exe"), env.ProgramFiles && win32.join(env.ProgramFiles, "Emdash", "Emdash.exe")].filter(Boolean);
}

/** The program inside a macOS app folder, and what a Linux or Windows `exe` is used as given. */
export const macProgram = (app) => join(app, "Contents", "MacOS", "Emdash");

/**
 * `ctx` for this adapter: `{ driver, exe?, home?, version? }`: the platform driver; `exe`, the program (a Windows `Emdash.exe`, a macOS
 * `.app` folder, a Linux AppImage) when it is not where the installer puts it; `version`, the number to record when the program cannot
 * say it. `deps.run`, `deps.exists` and `deps.env` are replaced in tests.
 */
export function createEmdashAdapter(deps = {}) {
    const exec = deps.run ?? run;
    const exists = deps.exists ?? existsSync;
    const baseEnv = () => deps.env ?? process.env;
    let launched = null;
    let found = null;

    const where = async (ctx) => {
        if (found && !ctx.exe) return found;
        if (ctx.exe) return (found = ctx.exe.endsWith(".app") ? macProgram(ctx.exe) : ctx.exe);
        if (ctx.driver?.os === "windows") return (found = windowsCandidates(baseEnv()).find((p) => exists(p)) ?? null);
        return (found = null);
    };

    return {
        describe: () => ({ id: "emdash", name: "Emdash", kind: "desktop", platforms: ["windows", "macos", "linux"], acceptsMockEndpoint: true, scriptable: false, agentReadyMarker: false }),

        async locate(ctx) {
            const exe = await where(ctx);
            return exe ? { exe } : null;
        },
        async install() {
            throw new Error("Emdash is installed by a person (its installer, the DMG or the AppImage): the harness only finds it");
        },
        async uninstall() {},

        /** The version the program file reports on Windows (its product version), else the one given as `version`. */
        async version(ctx) {
            if (ctx.version) return ctx.version;
            const exe = await where(ctx);
            if (!exe) throw new Error("Emdash is not installed (not in the installer's folder, and no `exe` given)");
            if (ctx.driver?.os !== "windows") throw new Error("give the Emdash version as `version`: the program cannot say it without starting");
            const out = await exec("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", `(Get-Item -LiteralPath '${exe.replace(/'/g, "''")}').VersionInfo.ProductVersion`]);
            return out.trim();
        },

        /**
         * The environment to start with: the person's own, with the product's telemetry switched off. The product keeps its profile in the
         * machine's own folder (a packaged build cannot be pointed elsewhere here without losing the answered onboarding), so the host is
         * restored to a clean snapshot after the lab, and the onboarding is answered once by hand beforehand (a first run is then not
         * measured, and the result says so).
         */
        async settings(ctx) {
            const exe = await where(ctx);
            if (!exe) throw new Error("Emdash is not installed (not in the installer's folder, and no `exe` given)");
            return { env: { ...baseEnv(), ...(ctx.env ?? {}), TELEMETRY_ENABLED: "false" }, settingsFiles: [], settingsBeforeFirstStart: false, firstRunQuestionsAnswered: false };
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

        /** The program is the root; its workers and helpers are its descendants, and the install folder names the ones that detach. */
        processTree(ctx, started) {
            return { roots: started ? [started.pid] : [], installPath: found ? [dirOf(found)] : (ctx.installPath ?? null), daemons: ctx.daemons ?? [] };
        },

        async session() {
            throw new Error("Emdash sessions (S1 and later) are a later stage: only launch and idle runs exist for it yet");
        },

        /** Asks the app's window to close and waits for the tree to leave (with the window closed it may stay in the tray, so the tree is ended). */
        async stop(ctx = {}) {
            const pids = ctx.tree?.length ? ctx.tree : launched ? [launched.pid] : [];
            if (pids.length > 0 && ctx.driver?.quit) await ctx.driver.quit(pids);
        },
    };
}

export default createEmdashAdapter();
