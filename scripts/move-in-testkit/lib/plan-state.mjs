// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Reading the shared Move in plan folder (`<dataDir>/move-in/<plan-id>/` plus `move-in/last.json` and
// `move-in/ongoing.json`). The runner snapshots the shareable plan files at key steps; `secrets.json` is
// host-only and only the scorer reads it directly, never copied into a snapshot.

import fs from "node:fs";
import path from "node:path";

export const PLAN_FILES = [
    "inventory.json",
    "plan.ndjson",
    "domains.json",
    "team.json",
    "ingest-report.json",
    "ingest.json",
    "ready.json",
    "dreaming.json",
    "approvals.json",
    "environment.json",
    "undo.json",
    "vault-requests.json",
];
export const HOST_ONLY_FILES = ["secrets.json"];

export function readJsonFile(file) {
    try {
        return { exists: true, value: JSON.parse(fs.readFileSync(file, "utf8")) };
    } catch (error) {
        if (error?.code === "ENOENT") return { exists: false, value: null };
        return { exists: true, value: null, error: error.message };
    }
}

/**
 * Find the folder that holds `move-in/` under an AgentMux data root. Installed builds keep data under
 * `channels/<ch>/versions/<v>/data/`; older/dev layouts keep it at the root. Searches the tree for the
 * `move-in` folder (a `last.json` or a plan folder inside) and falls back to the root.
 */
export function findMoveInRoot(dataRoot) {
    const root = path.resolve(dataRoot);
    if (!fs.existsSync(root)) return root;
    const isMoveInDir = (dir) => {
        try {
            if (!fs.statSync(dir).isDirectory()) return false;
            if (fs.existsSync(path.join(dir, "last.json"))) return true;
            return fs.readdirSync(dir, { withFileTypes: true }).some((e) => e.isDirectory());
        } catch {
            return false;
        }
    };
    if (isMoveInDir(path.join(root, "move-in"))) return root;
    let found = null;
    const walk = (dir, depth) => {
        if (found || depth < 0) return;
        let entries;
        try {
            entries = fs.readdirSync(dir, { withFileTypes: true });
        } catch {
            return;
        }
        for (const entry of entries) {
            if (!entry.isDirectory()) continue;
            const full = path.join(dir, entry.name);
            if (entry.name === "move-in" && isMoveInDir(full)) {
                found = dir;
                return;
            }
            if (["node_modules", "cef-cache", "cache", "snapshots", "backups", "logs", "shell"].includes(entry.name)) continue;
            walk(full, depth - 1);
        }
    };
    walk(root, 6);
    return found ?? root;
}

export function planRootOf(dataDir) {
    return findMoveInRoot(dataDir);
}

export function readLastPlanId(dataDir) {
    const root = findMoveInRoot(dataDir);
    const last = readJsonFile(path.join(root, "move-in", "last.json"));
    return typeof last.value?.planId === "string" ? last.value.planId : null;
}

export function planDirOf(dataDir, planId) {
    return path.join(findMoveInRoot(dataDir), "move-in", planId);
}

/** Read a plan folder: every known JSON file plus ongoing state; secrets only when asked. */
export function readPlanState(dataDir, { planId = null, includeSecrets = false } = {}) {
    const root = findMoveInRoot(dataDir);
    const id = planId ?? readLastPlanId(dataDir);
    const state = {
        dataDir: path.resolve(dataDir),
        planRoot: root,
        planId: id,
        planDir: id ? path.join(root, "move-in", id) : null,
        last: readJsonFile(path.join(root, "move-in", "last.json")).value,
        ongoing: readJsonFile(path.join(root, "move-in", "ongoing.json")).value,
        files: {},
        errors: {},
    };
    if (!id) return state;
    for (const name of PLAN_FILES) {
        const file = path.join(state.planDir, name);
        if (name.endsWith(".ndjson")) {
            if (fs.existsSync(file)) {
                try {
                    const text = fs.readFileSync(file, "utf8");
                    state.files[name] = text
                        .split(/\r?\n/)
                        .filter(Boolean)
                        .map((line) => JSON.parse(line));
                } catch (error) {
                    state.errors[name] = error.message;
                }
            }
        } else {
            const read = readJsonFile(file);
            if (read.exists) {
                if (read.error) state.errors[name] = read.error;
                else state.files[name] = read.value;
            }
        }
    }
    if (includeSecrets) {
        const read = readJsonFile(path.join(state.planDir, "secrets.json"));
        if (read.exists && !read.error) state.secrets = read.value;
    }
    return state;
}

/** Host-only secrets record (the scorer uses it to compare planted values; never copied into reports). */
export function readHostSecrets(dataDir, planId = null) {
    const id = planId ?? readLastPlanId(dataDir);
    if (!id) return null;
    const read = readJsonFile(path.join(planDirOf(dataDir, id), "secrets.json"));
    return read.exists && !read.error ? read.value : null;
}

/**
 * Copy the shareable plan files (excluding secrets.json) and ongoing state into `<destDir>/<label>/`.
 * Returns the snapshot directory and the names written.
 */
export function snapshotPlanState({ dataDir, destDir, label, planId = null } = {}) {
    const state = readPlanState(dataDir, { planId, includeSecrets: false });
    const target = path.join(path.resolve(destDir), label);
    fs.mkdirSync(target, { recursive: true });
    const written = [];
    if (state.planId) {
        fs.writeFileSync(
            path.join(target, "last.json"),
            JSON.stringify({ planId: state.planId, capturedAt: new Date().toISOString() }, null, 2) + "\n"
        );
        written.push("last.json");
        for (const name of PLAN_FILES) {
            const source = path.join(state.planDir, name);
            if (!fs.existsSync(source)) continue;
            fs.copyFileSync(source, path.join(target, name));
            written.push(name);
        }
    }
    if (state.ongoing != null) {
        fs.writeFileSync(path.join(target, "ongoing.json"), JSON.stringify(state.ongoing, null, 2) + "\n");
        written.push("ongoing.json");
    }
    return { dir: target, files: written, planId: state.planId };
}

/** Read a plan snapshot written by snapshotPlanState. */
export function readPlanSnapshot(snapshotDir) {
    const out = { files: {}, value: {} };
    if (!fs.existsSync(snapshotDir)) return out;
    for (const name of [...PLAN_FILES, "ongoing.json", "last.json"]) {
        const file = path.join(snapshotDir, name);
        if (!fs.existsSync(file)) continue;
        out.files[name] = file;
        if (name.endsWith(".ndjson")) {
            try {
                out.value[name] = fs
                    .readFileSync(file, "utf8")
                    .split(/\r?\n/)
                    .filter(Boolean)
                    .map((line) => JSON.parse(line));
            } catch {
                out.value[name] = null;
            }
        } else {
            const read = readJsonFile(file);
            out.value[name] = read.error ? null : read.value;
        }
    }
    return out;
}
