// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Per-platform build resolution, clean launch environment and exact-PID process stopping for Move in test
// kit runs. The runner never touches another user's home or AgentMux data: a launch plan clears every
// inherited AGENTMUX_* variable and points HOME / app-data at the fresh profile it was given.

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { SetupError } from "./profile.mjs";

export function isPidAlive(pid) {
    if (!Number.isInteger(pid) || pid <= 0) return false;
    try {
        process.kill(pid, 0);
        return true;
    } catch (error) {
        return error?.code === "EPERM";
    }
}

/** Find an executable on PATH (POSIX or Windows PATHEXT). */
export function findInPath(name, env = process.env, platform = process.platform) {
    const dirs = String(env.PATH || env.Path || "").split(path.delimiter).filter(Boolean);
    const exts = platform === "win32" ? String(env.PATHEXT || ".EXE;.CMD;.BAT").split(";").filter(Boolean) : [""];
    for (const dir of dirs) {
        for (const ext of exts) {
            const candidate = path.join(dir, name + ext);
            try {
                const stat = fs.statSync(candidate);
                if (stat.isFile()) return candidate;
            } catch {
                // keep looking
            }
        }
    }
    return null;
}

function isExecutableFile(p, platform = process.platform) {
    try {
        const stat = fs.statSync(p);
        if (!stat.isFile()) return false;
        if (platform === "win32") return /\.(exe|cmd|bat)$/i.test(p);
        fs.accessSync(p, fs.constants.X_OK);
        return true;
    } catch {
        return false;
    }
}

/**
 * Resolve the executable to start from a build path: a directory holding an unpacked build, an `.app`
 * bundle (macOS), or the executable file itself.
 */
export function resolveBuild(buildPath, platform = process.platform) {
    const resolved = path.resolve(buildPath);
    if (!fs.existsSync(resolved)) throw new SetupError(`build path does not exist: ${resolved}`);
    const stat = fs.statSync(resolved);
    if (stat.isFile()) {
        if (!isExecutableFile(resolved, platform)) throw new SetupError(`build file is not executable: ${resolved}`);
        return {
            executable: resolved,
            rootDir: path.dirname(resolved),
            artifactKind: platform === "macos" && resolved.endsWith(".app") ? "app-bundle" : "executable",
        };
    }
    if (platform === "windows") {
        const exe = path.join(resolved, "agentmux.exe");
        if (!fs.existsSync(exe)) throw new SetupError(`no agentmux.exe in build directory: ${resolved}`);
        return { executable: exe, rootDir: resolved, artifactKind: "unpacked-directory" };
    }
    if (platform === "macos") {
        const entries = fs.readdirSync(resolved, { withFileTypes: true });
        const app = entries.find((e) => e.isDirectory() && e.name.endsWith(".app"));
        const bundle = resolved.endsWith(".app") ? resolved : app ? path.join(resolved, app.name) : null;
        if (!bundle) throw new SetupError(`no .app bundle in build directory: ${resolved}`);
        const macosDir = path.join(bundle, "Contents", "MacOS");
        if (!fs.existsSync(macosDir)) throw new SetupError(`app bundle has no Contents/MacOS: ${bundle}`);
        const candidates = fs.readdirSync(macosDir).map((n) => path.join(macosDir, n));
        const executable = candidates.find((p) => isExecutableFile(p, platform));
        if (!executable) throw new SetupError(`app bundle has no executable: ${bundle}`);
        return { executable, rootDir: bundle, artifactKind: "app-bundle" };
    }
    const preferred = ["agentmux", "AgentMux", "agentmux.AppImage", "AgentMux.AppImage"];
    for (const name of preferred) {
        const candidate = path.join(resolved, name);
        if (isExecutableFile(candidate, platform)) return { executable: candidate, rootDir: resolved, artifactKind: "unpacked-directory" };
    }
    const entries = fs.readdirSync(resolved, { withFileTypes: true });
    const executable = entries.find((e) => e.isFile() && isExecutableFile(path.join(resolved, e.name), platform));
    if (!executable) throw new SetupError(`no executable in build directory: ${resolved}`);
    return { executable: path.join(resolved, executable.name), rootDir: resolved, artifactKind: "unpacked-directory" };
}

/** Environment for a clean build on a profile: all AGENTMUX_* cleared, profile paths set, test flags on. */
export function launchEnv(platform, { home, appdata, baseEnv = process.env, offscreen = true } = {}) {
    const env = {};
    for (const [key, value] of Object.entries(baseEnv)) {
        if (key.startsWith("AGENTMUX_")) continue;
        env[key] = value;
    }
    const resolvedHome = path.resolve(home);
    const resolvedAppdata = path.resolve(appdata);
    env.HOME = resolvedHome;
    env.USERPROFILE = resolvedHome;
    if (platform === "windows") {
        env.APPDATA = resolvedAppdata;
        env.LOCALAPPDATA = path.join(resolvedHome, "AppData", "Local");
        env.HOMEDRIVE = path.parse(resolvedHome).root.replace(/[\\/]+$/, "");
        env.HOMEPATH = resolvedHome.slice(env.HOMEDRIVE.length) || "\\";
    } else if (platform === "linux") {
        env.XDG_CONFIG_HOME = resolvedAppdata;
        env.XDG_DATA_HOME = path.join(resolvedHome, ".local", "share");
        env.XDG_CACHE_HOME = path.join(resolvedHome, ".cache");
    }
    // Pin the app's whole state tree to this profile's own ~/.agentmux; this is the override the app's
    // test paths honour on every OS, so a run can never read or write another profile's data.
    env.AGENTMUX_HOME_OVERRIDE = path.join(resolvedHome, ".agentmux");
    // Release/portable builds keep CDP off unless asked; opt in on its default port (the build publishes the
    // actual port it binds in its discovery file).
    env.AGENTMUX_CDP_PORT = "auto";
    env.AGENTMUX_TEST_HARNESS = "1";
    if (offscreen) env.AGENTMUX_TEST_OFFSCREEN = "1";
    return env;
}

/**
 * Build the launch plan (command, args, env, cwd) for a platform. No process is started here.
 * Linux uses an existing DISPLAY, or `xvfb-run` when none is set; the report notes which.
 */
export function launchPlan(platform, { buildPath, home, appdata, baseEnv = process.env, offscreen = true, xvfb = "auto", unsandboxed = false, extraArgs = [] } = {}) {
    const build = resolveBuild(buildPath, platform);
    const env = launchEnv(platform, { home, appdata, baseEnv, offscreen });
    const args = [...extraArgs];
    const notes = [];
    let command = build.executable;
    let cwd = build.rootDir;
    if (unsandboxed) {
        args.push("--no-sandbox");
        notes.push("unsandboxed switch used (--no-sandbox)");
    }
    if (platform === "linux") {
        if (xvfb === "on" || (xvfb === "auto" && !baseEnv.DISPLAY && !baseEnv.WAYLAND_DISPLAY)) {
            const xvfbRun = findInPath("xvfb-run", baseEnv, "linux");
            if (!xvfbRun) {
                throw new SetupError("no X11 display is set and xvfb-run is not on PATH", {
                    exitCode: 2,
                    details: { display: baseEnv.DISPLAY ?? null, xvfb: true },
                });
            }
            command = xvfbRun;
            args.splice(0, args.length, "-a", "-s", "-screen 0 1280x1024x24", build.executable, ...args);
            notes.push("xvfb-run virtual display");
        } else if (!baseEnv.DISPLAY && !baseEnv.WAYLAND_DISPLAY && xvfb !== "off") {
            notes.push("headless display policy");
        }
    }
    if (platform === "macos") notes.push("macOS test window mode (AGENTMUX_TEST_OFFSCREEN=1)");
    return {
        command,
        args,
        env,
        cwd,
        executable: build.executable,
        rootDir: build.rootDir,
        artifactKind: build.artifactKind,
        sandbox: unsandboxed ? "unsandboxed" : "default",
        notes,
    };
}

/** Stop exactly one recorded PID and its own child tree. Never matches by image name or command line. */
export async function terminatePid(pid, { platform = process.platform, timeoutMs = 12000 } = {}) {
    if (!isPidAlive(pid)) return { pid, stopped: true, alreadyGone: true };
    if (platform === "win32" || platform === "windows") {
        spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"], { stdio: "ignore", windowsHide: true });
    } else {
        try {
            process.kill(pid, "SIGTERM");
        } catch {
            // already gone
        }
    }
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
        if (!isPidAlive(pid)) return { pid, stopped: true };
        await new Promise((resolve) => setTimeout(resolve, 150));
    }
    if (platform !== "win32" && platform !== "windows") {
        try {
            process.kill(pid, "SIGKILL");
        } catch {
            // gone
        }
        await new Promise((resolve) => setTimeout(resolve, 300));
    }
    return { pid, stopped: !isPidAlive(pid), timedOut: isPidAlive(pid) };
}

/** The platform adapter shape used by the runner and tests. */
export function adapterFor(platform) {
    return {
        platform,
        resolveBuild: (buildPath) => resolveBuild(buildPath, platform),
        launchEnv: (opts) => launchEnv(platform, opts),
        launchPlan: (opts) => launchPlan(platform, opts),
        terminatePid: (pid, opts) => terminatePid(pid, { platform, ...opts }),
    };
}
