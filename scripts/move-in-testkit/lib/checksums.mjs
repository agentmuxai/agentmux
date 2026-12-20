// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// SHA-256 checksums for the Move in test kit fixture sources. The runner records every source file before
// launch and after the run so the scorer can prove originals were untouched; no source file is ever written
// by the kit after staging.

import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const CHUNK = 4 * 1024 * 1024;

export function sha256Buffer(data) {
    return createHash("sha256").update(data).digest("hex");
}

/** SHA-256 of a file on disk, streamed so a large session does not sit in memory. */
export function sha256File(filePath) {
    const hash = createHash("sha256");
    const fd = fs.openSync(filePath, "r");
    try {
        const buf = Buffer.allocUnsafe(CHUNK);
        for (;;) {
            const n = fs.readSync(fd, buf, 0, buf.length, null);
            if (n <= 0) break;
            hash.update(n === buf.length ? buf : buf.subarray(0, n));
        }
    } finally {
        fs.closeSync(fd);
    }
    return hash.digest("hex");
}

/** Normalise an absolute path for equality comparisons (case-insensitive on Windows). */
export function pathKey(p, platform = process.platform) {
    const resolved = path.resolve(p);
    return platform === "win32" || platform === "windows" ? resolved.toLowerCase() : resolved;
}

/**
 * Checksum a list of expected file entries read from disk.
 * Each entry needs `targetPath` (or `path`); root/relPath are preserved for reports.
 */
export function hashEntries(entries, platform = process.platform) {
    const out = [];
    for (const entry of entries) {
        const targetPath = entry.targetPath ?? entry.path;
        try {
            const stat = fs.statSync(targetPath);
            out.push({
                ...(entry.root !== undefined ? { root: entry.root } : {}),
                ...(entry.relPath !== undefined ? { relPath: entry.relPath } : {}),
                targetPath,
                bytes: stat.size,
                sha256: sha256File(targetPath),
            });
        } catch {
            // A file the app deleted or moved is omitted so compareChecksums reports it in `missing` instead
            // of turning the originals-touched finding into a run_failed setup error.
        }
    }
    return out;
}

/**
 * Compare two checksum lists by path. Returns {same, changed, missing, added, pairs}.
 * `before` entries may carry root/relPath; `after` entries carry targetPath.
 */
export function compareChecksums(before, after, platform = process.platform) {
    const keyOf = (e) => pathKey(e.targetPath ?? e.path, platform);
    const beforeMap = new Map(before.map((e) => [keyOf(e), e]));
    const afterMap = new Map(after.map((e) => [keyOf(e), e]));
    const changed = [];
    const missing = [];
    const added = [];
    const pairs = [];
    for (const [key, b] of beforeMap) {
        const a = afterMap.get(key);
        if (!a) {
            missing.push({ path: b.targetPath ?? b.path, before: b });
            continue;
        }
        const same = b.sha256 === a.sha256 && b.bytes === a.bytes;
        pairs.push({ path: b.targetPath ?? b.path, before: b, after: a, same });
        if (!same) changed.push({ path: b.targetPath ?? b.path, before: b, after: a });
    }
    for (const [key, a] of afterMap) {
        if (!beforeMap.has(key)) added.push({ path: a.targetPath ?? a.path, after: a });
    }
    return { same: changed.length === 0 && missing.length === 0 && added.length === 0, changed, missing, added, pairs };
}

/**
 * Files under the source directories that were not in the recorded list: SQLite sidecars, temp files, new
 * files. Directories are walked from the recorded files' parent folders; ignores nothing that exists under
 * them, because a clean run leaves the fixture tree exactly as staged.
 */
export function findUnexpectedFiles(expectedEntries, platform = process.platform) {
    const expected = new Set(expectedEntries.map((e) => pathKey(e.targetPath ?? e.path, platform)));
    const dirs = new Set();
    for (const e of expectedEntries) {
        const p = e.targetPath ?? e.path;
        dirs.add(path.dirname(path.resolve(p)));
    }
    const found = new Set();
    const walk = (dir) => {
        let entries;
        try {
            entries = fs.readdirSync(dir, { withFileTypes: true });
        } catch {
            return;
        }
        for (const entry of entries) {
            const full = path.join(dir, entry.name);
            if (entry.isDirectory()) walk(full);
            else if (entry.isFile() || entry.isSymbolicLink()) found.add(full);
            else if (entry.isDirectory() === false) found.add(full);
        }
    };
    for (const dir of dirs) walk(dir);
    const extras = [];
    for (const file of found) {
        if (!expected.has(pathKey(file, platform))) extras.push(file);
    }
    extras.sort();
    return extras;
}

/** Which source directories belong to the fixture (for sidecar checks). */
export function sourceDirectories(entries) {
    return [...new Set(entries.map((e) => path.dirname(path.resolve(e.targetPath ?? e.path))))].sort();
}
