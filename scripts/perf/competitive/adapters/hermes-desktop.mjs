// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Hermes Desktop adapter (Nous Research's desktop app for Hermes Agent: an Electron shell with a React chat surface, over a
// gateway process that keeps running after the app is quit). It is compared like with like against AgentMux's window: the first
// window, the first content, the first echoed input, and the memory of the whole tree with no agent started. No model is involved
// at this stage (the app is launched and left at its start screen), so there is no mock endpoint yet; sessions are a later stage.
//
// Where the app is: Windows installs it as a Microsoft Store or .appinstaller package (a signed MSIX), found here by its package name;
// macOS as `Hermes Agent.app`; Linux as an AppImage given as `exe`. A packaged app is started through its package identity
// (`explorer.exe shell:AppsFolder\<id>`), so the process that is launched is not the app: the app and its helpers are the processes
// that start afterwards from the package's folders. The gateway the app starts runs from the product's own data folder and is
// counted, and ended when the run ends, so the next launch starts it again (a gateway left running would make every later launch a
// faster one). What is not known from the documentation is marked "unverified": the first run prints the tree it measured.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 2, 3, 4.2.

import { execFile } from "node:child_process";
import { join } from "node:path";

const run = (file, args) => new Promise((resolve, reject) => execFile(file, args, { timeout: 60000, windowsHide: true }, (err, stdout) => (err ? reject(err) : resolve(String(stdout)))));

const POWERSHELL = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command"];

/** The installed Windows package whose name has `hermes` in it: its folder, family name and the id the shell starts it by. */
const FIND_PACKAGE = `$p = Get-AppxPackage | Where-Object { $_.Name -match 'hermes' -or $_.PackageFamilyName -match 'hermes' } | Select-Object -First 1
if ($p) {
  $app = (Get-AppxPackageManifest $p).Package.Applications.Application | Select-Object -First 1
  [pscustomobject]@{ name = $p.Name; version = [string]$p.Version; installLocation = $p.InstallLocation; family = $p.PackageFamilyName; appId = $app.Id } | ConvertTo-Json -Compress
}`;

/** What `Get-AppxPackage` printed, as `{ name, version, installLocation, family, appId }`, or null when no package matched. */
export const parsePackage = (text) => {
    const t = String(text).trim();
    return t ? JSON.parse(t) : null;
};

/** The program inside a macOS app folder (`Hermes Agent.app`), and the one run directly (a Linux AppImage, a Windows executable). */
export const macProgram = (app) => join(app, "Contents", "MacOS", "Hermes Agent");

/**
 * `ctx` for this adapter: `{ driver, exe?, home, localAppData?, daemons?, fresh? }`: the platform driver; `exe`, the program to run (an
 * AppImage, a macOS `.app` folder or a Windows executable) when the app is not a Windows package; `home`, the run's private folder
 * (the product's own data folder is theirs on a packaged install: see `settings`). `deps.run`, `deps.env` and `deps.fs` are replaced in tests.
 */
export function createHermesDesktopAdapter(deps = {}) {
    const exec = deps.run ?? run;
    let launched = null;
    let found = null;

    return {
        describe: () => ({ id: "hermes-desktop", name: "Hermes Agent desktop", kind: "desktop", platforms: ["windows", "macos", "linux"], acceptsMockEndpoint: true, scriptable: false, agentReadyMarker: false }),

        /** What is installed: `{ package }` on Windows, `{ exe }` elsewhere (or when given), null when nothing is found. */
        async locate(ctx) {
            if (ctx.exe) return (found = { exe: ctx.exe.endsWith(".app") ? macProgram(ctx.exe) : ctx.exe });
            if (ctx.driver.os !== "windows") return (found = null);
            const pkg = parsePackage(await exec("powershell.exe", [...POWERSHELL, FIND_PACKAGE]));
            return (found = pkg ? { package: pkg } : null);
        },
        async install() {
            throw new Error("Hermes Desktop is installed by a person (the Microsoft Store, the .appinstaller file, the DMG or the AppImage): the harness only finds it");
        },
        async uninstall() {},

        /** The version of the installed package (Windows), or what the program reports (`--version`) elsewhere. */
        async version(ctx) {
            const where = found ?? (await this.locate(ctx));
            if (where?.package) return where.package.version;
            if (!where?.exe) throw new Error("Hermes Desktop is not installed (no package named hermes, and no `exe` given)");
            return (await exec(where.exe, ["--version"])).trim().split("\n")[0];
        },

        /**
         * The environment to start with. A packaged app is started through the shell, which gives it the person's environment, not this one,
         * and keeps its data in the package's own folders, so there the run uses the machine's own profile of the product: the host is
         * restored to a clean snapshot after the lab, and the start screen's first-run questions are answered once by hand beforehand
         * (a first run is then not measured, and the result says so). Elsewhere `HERMES_HOME` is the run's own folder.
         */
        async settings(ctx) {
            const where = found ?? (await this.locate(ctx));
            if (!where) throw new Error("Hermes Desktop is not installed (no package named hermes, and no `exe` given)");
            const env = where.package ? {} : { ...(deps.env ?? process.env), ...(ctx.home ? { HERMES_HOME: join(ctx.home, "hermes") } : {}), ...(ctx.env ?? {}) };
            return { env, settingsFiles: [], settingsBeforeFirstStart: false, firstRunQuestionsAnswered: false };
        },

        async launch(ctx) {
            const where = found ?? (await this.locate(ctx));
            if (where.package) {
                const id = `${where.package.family}!${where.package.appId}`;
                launched = await ctx.driver.spawn({ exe: "explorer.exe", args: [`shell:AppsFolder\\${id}`] });
            } else {
                launched = await ctx.driver.spawn({ exe: where.exe, args: ctx.args ?? [], env: ctx.env, cwd: ctx.cwd });
            }
            return launched;
        },

        /** The agent-ready marker needs a session through the app's custom endpoint: a later stage. */
        async ready() {
            return null;
        },

        /**
         * The app is not a child of the process that started it when it is a package, so its processes are those that start after the launch from
         * its folders: the package's own, and the product's data folders where the gateway's runtime runs from (unverified: the first run prints
         * the tree it measured, to be checked against the app's real processes).
         */
        processTree(ctx, started) {
            const where = found;
            const local = ctx.localAppData ?? deps.env?.LOCALAPPDATA ?? process.env.LOCALAPPDATA;
            const paths = where?.package ? [where.package.installLocation, local && join(local, "Packages", where.package.family), local && join(local, "hermes")] : [ctx.home && join(ctx.home, "hermes"), ctx.installPath];
            return { roots: started ? [started.pid] : [], installPath: paths.filter(Boolean), daemons: ctx.daemons ?? [] };
        },

        async session() {
            throw new Error("Hermes Desktop sessions (S1 and later) are a later stage: only launch and idle runs exist for it yet");
        },

        /** Asks the app's window to close and waits for the tree to leave; the gateway is ended by the runner afterwards. */
        async stop(ctx = {}) {
            const pids = ctx.tree ?? [];
            if (pids.length > 0 && ctx.driver?.quit) await ctx.driver.quit(pids);
        },
    };
}

export default createHermesDesktopAdapter();
