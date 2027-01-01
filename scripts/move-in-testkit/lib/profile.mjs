// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Fresh-profile preflight, fixture staging and reset for the Move in test kit. The runner executes inside a
// fresh OS user profile (or a clean VM snapshot); every path it creates is recorded before it is written and
// reset removes exactly those paths. A profile that is not fresh is refused before anything changes.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathKey, sha256File } from "./checksums.mjs";

export class SetupError extends Error {
    constructor(message, { exitCode = 2, kind = "setup_error", details = null } = {}) {
        super(message);
        this.name = "SetupError";
        this.exitCode = exitCode;
        this.kind = kind;
        this.details = details;
    }
}

/** Default profile folders for a platform (the fresh user's home and app-data folder). */
export function defaultProfilePaths(platform, env = process.env, homedir = os.homedir()) {
    if (platform === "windows") {
        const home = env.USERPROFILE || env.HOME || homedir;
        const appdata = env.APPDATA || path.join(home, "AppData", "Roaming");
        return { home, appdata };
    }
    if (platform === "macos") {
        const home = env.HOME || homedir;
        return { home, appdata: path.join(home, "Library", "Application Support") };
    }
    const home = env.HOME || homedir;
    return { home, appdata: env.XDG_CONFIG_HOME || path.join(home, ".config") };
}

/** AgentMux's own data root inside a profile (`~/.agentmux`). */
export function agentmuxDataDir(home) {
    return path.join(home, ".agentmux");
}

function isInside(root, target, platform = process.platform) {
    const rel = path.relative(path.resolve(root), path.resolve(target));
    return rel !== "" && !rel.startsWith("..") && !path.isAbsolute(rel);
}

/** The absolute fixture target path for a ground-truth file entry on this profile. */
export function targetOfFile(file, home, appdata) {
    const root = file.root === "home" ? home : file.root === "appdata" ? appdata : null;
    if (!root) throw new Error(`fixture file has unknown root: ${file.root}`);
    return path.join(path.resolve(root), ...file.relPath.split("/"));
}

/** Every absolute path the fixture will write into the profile. */
export function fixtureTargetPaths(groundTruth, home, appdata) {
    return groundTruth.files.map((f) => targetOfFile(f, home, appdata));
}

/**
 * Freshness preflight: nothing is created or deleted here. Refuses with the reasons when the AgentMux data
 * directory already exists or any fixture target path already exists.
 */
export function preflightFreshProfile({ groundTruth, home, appdata, platform = process.platform } = {}) {
    const reasons = [];
    const resolvedHome = path.resolve(home);
    const resolvedAppdata = path.resolve(appdata);
    const dataDir = agentmuxDataDir(resolvedHome);
    if (!fs.existsSync(resolvedHome)) reasons.push(`profile home does not exist: ${resolvedHome}`);
    else if (!fs.statSync(resolvedHome).isDirectory()) reasons.push(`profile home is not a folder: ${resolvedHome}`);
    if (fs.existsSync(resolvedAppdata) && !fs.statSync(resolvedAppdata).isDirectory()) {
        reasons.push(`profile app-data path is not a folder: ${resolvedAppdata}`);
    }
    if (fs.existsSync(dataDir)) reasons.push(`an AgentMux data directory already exists: ${dataDir}`);
    if (groundTruth) {
        if (pathKey(groundTruth.home, platform) !== pathKey(resolvedHome, platform)) {
            reasons.push(`fixture home ${groundTruth.home} is not this profile's home ${resolvedHome}`);
        }
        if (pathKey(groundTruth.appdata, platform) !== pathKey(resolvedAppdata, platform)) {
            reasons.push(`fixture appdata ${groundTruth.appdata} is not this profile's appdata ${resolvedAppdata}`);
        }
        for (const target of fixtureTargetPaths(groundTruth, resolvedHome, resolvedAppdata)) {
            if (fs.existsSync(target)) reasons.push(`fixture target already exists: ${target}`);
        }
    }
    return { ok: reasons.length === 0, reasons, dataDir };
}

/**
 * Copy a generated fixture tree into the profile and write staged.json (absolute target paths plus SHA-256
 * of every source file) and recorded.json (every path created, for reset).
 */
export function stageFixture({ fixtureDir, groundTruth, home, appdata, runDir, platform = process.platform } = {}) {
    const resolvedHome = path.resolve(home);
    const resolvedAppdata = path.resolve(appdata);
    const resolvedRunDir = path.resolve(runDir);
    const pre = preflightFreshProfile({ groundTruth, home: resolvedHome, appdata: resolvedAppdata, platform });
    if (!pre.ok) {
        throw new SetupError(`profile is not fresh: ${pre.reasons[0]}`, {
            exitCode: 2,
            details: { reasons: pre.reasons },
        });
    }
    fs.mkdirSync(resolvedRunDir, { recursive: true });
    const dataDir = pre.dataDir;
    const planned = [];
    const plannedSet = new Set();
    const track = (p) => {
        const key = pathKey(p, platform);
        if (plannedSet.has(key)) return;
        plannedSet.add(key);
        planned.push(path.resolve(p));
    };
    const fileSpecs = [];
    for (const file of groundTruth.files) {
        const homeRoot = file.root === "home" ? resolvedHome : resolvedAppdata;
        const dest = path.join(homeRoot, ...file.relPath.split("/"));
        const recordedTarget = targetOfFile(file, resolvedHome, resolvedAppdata);
        if (pathKey(dest, platform) !== pathKey(recordedTarget, platform)) {
            throw new SetupError("fixture target does not match the profile paths");
        }
        if (!isInside(homeRoot, dest, platform)) {
            throw new SetupError(`fixture file escapes its root: ${file.relPath}`);
        }
        const source = path.join(path.resolve(fixtureDir), file.root, ...file.relPath.split("/"));
        if (!fs.existsSync(source)) {
            throw new SetupError(`fixture source file is missing: ${file.relPath}`);
        }
        if (fs.existsSync(dest)) {
            throw new SetupError(`fixture target already exists: ${dest}`);
        }
        // Plan every missing ancestor folder (top-down) and the file itself before creating anything.
        const missingDirs = [];
        let current = path.dirname(dest);
        while (!fs.existsSync(current)) {
            missingDirs.push(current);
            const parent = path.dirname(current);
            if (parent === current) break;
            current = parent;
        }
        for (const d of missingDirs.reverse()) track(d);
        track(dest);
        fileSpecs.push({ file, dest, source });
    }
    // Record every path before the first write, so an interrupted staging can always be reset safely.
    const recorded = {
        version: 1,
        home: resolvedHome,
        appdata: resolvedAppdata,
        dataDir,
        createdPaths: planned,
        dataDirCreatedByApp: dataDir,
    };
    const recordPath = path.join(resolvedRunDir, "recorded.json");
    fs.writeFileSync(recordPath, JSON.stringify(recorded, null, 2) + "\n");
    const files = [];
    for (const { file, dest, source } of fileSpecs) {
        fs.mkdirSync(path.dirname(dest), { recursive: true });
        if (file.sparse) {
            const fd = fs.openSync(dest, "wx");
            try {
                fs.ftruncateSync(fd, file.bytes);
            } finally {
                fs.closeSync(fd);
            }
        } else {
            fs.copyFileSync(source, dest, fs.constants.COPYFILE_EXCL);
        }
        const sha = file.sparse ? file.sha256 : sha256File(dest);
        if (!file.sparse && sha !== file.sha256) {
            throw new SetupError(`staged file checksum differs from the fixture: ${file.relPath}`);
        }
        files.push({
            root: file.root,
            relPath: file.relPath,
            targetPath: dest,
            bytes: fs.statSync(dest).size,
            sha256: sha,
            ...(file.sparse ? { sparse: true } : {}),
        });
    }
    const staged = {
        schemaVersion: 1,
        fixtureId: groundTruth.fixtureId,
        persona: groundTruth.persona,
        platform: groundTruth.platform,
        seed: groundTruth.seed,
        home: resolvedHome,
        appdata: resolvedAppdata,
        dataDir,
        fixtureDir: path.resolve(fixtureDir),
        stagedAt: new Date().toISOString(),
        pathsVerified: true,
        files,
    };
    const stagedPath = path.join(resolvedRunDir, "staged.json");
    fs.writeFileSync(stagedPath, JSON.stringify(staged, null, 2) + "\n");
    return { staged, stagedPath, recordedPath: recordPath, dataDir, createdPaths: planned };
}

/**
 * Remove only the recorded paths (fixture files and directories, plus the profile's AgentMux data dir) in
 * reverse order. Refuses a recorded path outside the profile's home/appdata (or the profile root itself).
 */
export function resetProfile({ runDir, expect = null, platform = process.platform } = {}) {
    const recordPath = path.join(path.resolve(runDir), "recorded.json");
    if (!fs.existsSync(recordPath)) return { ok: true, removed: [], failed: [], refused: [], missingRecord: true };
    const recorded = JSON.parse(fs.readFileSync(recordPath, "utf8"));
    const home = path.resolve(recorded.home);
    const appdata = path.resolve(recorded.appdata);
    const roots = [home, appdata];
    const candidates = [...recorded.createdPaths];
    if (recorded.dataDirCreatedByApp) candidates.push(recorded.dataDirCreatedByApp);
    const removed = [];
    const failed = [];
    const refused = [];
    const seen = new Set();
    const list = candidates
        .filter((p) => {
            const k = pathKey(p, platform);
            if (seen.has(k)) return false;
            seen.add(k);
            return true;
        })
        .sort((a, b) => path.resolve(b).length - path.resolve(a).length);
    for (const p of list) {
        const resolved = path.resolve(p);
        const inside = roots.some((root) => {
            if (pathKey(root, platform) === pathKey(resolved, platform)) return false;
            return isInside(root, resolved, platform) || isInside(root, resolved, "linux");
        });
        if (!inside) {
            refused.push(resolved);
            continue;
        }
        try {
            if (!fs.existsSync(resolved)) continue;
            const stat = fs.lstatSync(resolved);
            if (stat.isDirectory() && !stat.isSymbolicLink()) fs.rmSync(resolved, { recursive: true, force: true });
            else fs.rmSync(resolved, { force: true });
            removed.push(resolved);
        } catch (error) {
            failed.push({ path: resolved, error: error.message });
        }
    }
    const leftover = list.filter((p) => fs.existsSync(p) && roots.some((root) => isInside(root, path.resolve(p), platform)));
    const dirtyExpected = expect
        ? expect.filter((p) => fs.existsSync(p)).map((p) => path.resolve(p))
        : [];
    return { ok: failed.length === 0 && refused.length === 0 && leftover.length === 0 && dirtyExpected.length === 0, removed, failed, refused, leftover, expectRemaining: dirtyExpected };
}

/** Whether a path exists (helper for tests and the runner's reset verification). */
export function pathExists(p) {
    return fs.existsSync(p);
}
