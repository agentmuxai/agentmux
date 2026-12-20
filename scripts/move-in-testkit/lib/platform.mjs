// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Platform path tables and path-shape helpers for the Move in test kit generator. The files are always
// written through the Node path module (the host's native paths under the generated tree); the strings
// embedded in the tool fixtures use the shape the requested platform's tools write, so Windows fixtures
// carry drive letters and backslashes even when they are generated on another host for conformance tests.

import path from "node:path";

export const PLATFORMS = ["windows", "macos", "linux"];

/** The environment folders the stores hang from, for a requested platform and target profile. */
export function rootsFor(platform, home, appdata) {
    const h = (...parts) => path.join(home, ...parts);
    const a = (...parts) => path.join(appdata, ...parts);
    return {
        home,
        appdata,
        claudeProjects: h(".claude", "projects"),
        codex: h(".codex"),
        codexSessions: h(".codex", "sessions"),
        codexArchived: h(".codex", "archived_sessions"),
        geminiTmp: h(".gemini", "tmp"),
        copilotState: h(".copilot", "session-state"),
        opencode: h(".local", "share", "opencode"),
        cursorGlobal: a("Cursor", "User", "globalStorage"),
        windsurfHome: h(".codeium", "windsurf", "cascade"),
        windsurfApp: a("Codeium", "Windsurf", "cascade"),
        antigravityHome: h(".gemini", "antigravity"),
        antigravityCli: h(".gemini", "antigravity-cli"),
        antigravityApp: a("Antigravity"),
        repositories: h("Repositories"),
        exports: h("Downloads", "My Exports"),
        // Which root each rendered tree file belongs to when the fixture is staged.
        homeRoot: home,
        appdataRoot: appdata,
        platform,
    };
}

/** Split a target path into (root, relative segments) for fixture storage and staging. */
export function fixtureTarget(platform, roots, targetPath) {
    const home = path.resolve(roots.home);
    const appdata = path.resolve(roots.appdata);
    const target = path.resolve(targetPath);
    if (target === home || target.startsWith(home + path.sep)) {
        return { root: "home", relPath: path.relative(home, target).split(path.sep), targetPath };
    }
    if (target === appdata || target.startsWith(appdata + path.sep)) {
        return { root: "appdata", relPath: path.relative(appdata, target).split(path.sep), targetPath };
    }
    throw new Error(`path ${targetPath} is outside the target home and appdata`);
}

function windowsHome(home) {
    return /^[A-Za-z]:[\\/]/.test(home);
}

function posixHome(home) {
    return !/^[A-Za-z]:[\\/]/.test(home) && home.startsWith("/");
}

/**
 * The base folder for path strings embedded in fixtures. If the target matches the requested platform's
 * native shape, use it; otherwise (for cross-host conformance runs) use a synthetic platform-shaped home.
 */
export function logicalBase(platform, persona, home) {
    if (platform === "windows" && windowsHome(home)) {
        return home.replace(/\//g, "\\").replace(/\\+$/, "");
    }
    if (platform !== "windows" && posixHome(home)) {
        return home.replace(/\\/g, "/").replace(/\/+$/, "");
    }
    if (platform === "windows") return `C:\\Users\\${persona}`;
    if (platform === "macos") return `/Users/${persona}`;
    return `/home/${persona}`;
}

/** Join a working-folder key (forward-slash relative folder) onto the logical base in the platform's style. */
export function logicalFolder(base, platform, folder) {
    if (platform === "windows") {
        return `${base}\\${folder.split("/").join("\\")}`;
    }
    return `${base}/${folder.split("/").join("/")}`;
}

/** A normalised domain key as Move in's `domains::normalise` makes it (separator/trailing-slash/case rules). */
export function normaliseCwd(cwd) {
    let key = cwd.trim().replace(/\\/g, "/");
    while (key.length > 1 && key.endsWith("/")) key = key.slice(0, -1);
    // Move in normalises on the host it runs on: Windows lowercases every key, other systems only a
    // Windows drive path. The generator runs on that same host during conformance.
    if (process.platform === "win32" || key[1] === ":") key = key.toLowerCase();
    return key;
}

/** The folder portion of normalized key; display name rule from domains.rs. */
export function displayName(key) {
    const trimmed = key.replace(/\/+$/, "");
    const last = trimmed.split("/").pop() ?? trimmed;
    const words = last.replace(/[-_]/g, " ").trim();
    if (!words) return "Work";
    return words.charAt(0).toUpperCase() + words.slice(1);
}

/** Claude Code's project directory name for a working folder (it does not carry meaning for the parser). */
export function claudeProjectFolder(cwd) {
    return cwd.replace(/[^A-Za-z0-9]/g, "-");
}
