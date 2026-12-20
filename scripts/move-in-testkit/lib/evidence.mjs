// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Raw store evidence captured before the profile is reset: copies of the SQLite stores (and their WAL/SHM
// sidecars), agent data and the host-only plan secrets file. The scorer reads these copies; the live profile
// is reset afterwards. Host-only files stay inside the local run directory and are never put in a report.

import fs from "node:fs";
import path from "node:path";
import { readPlanState } from "./plan-state.mjs";

const DB_FILE = /^(filestore|objects|identity-store|store|work-store|sagas)\.db(?:-(?:wal|shm))?$/;

function walkFiles(root, depth, out) {
    if (depth < 0 || !fs.existsSync(root)) return out;
    let entries;
    try {
        entries = fs.readdirSync(root, { withFileTypes: true });
    } catch {
        return out;
    }
    for (const entry of entries) {
        const full = path.join(root, entry.name);
        if (entry.isFile()) out.push(full);
        else if (entry.isDirectory() && !["cef-cache", "cache", "logs", "snapshots", "backups"].includes(entry.name)) {
            walkFiles(full, depth - 1, out);
        }
    }
    return out;
}

function copyTree(src, dest) {
    if (!fs.existsSync(src)) return 0;
    let count = 0;
    const walk = (from, to) => {
        const stat = fs.lstatSync(from);
        if (stat.isDirectory()) {
            fs.mkdirSync(to, { recursive: true });
            for (const entry of fs.readdirSync(from)) walk(path.join(from, entry), path.join(to, entry));
        } else if (stat.isFile()) {
            fs.mkdirSync(path.dirname(to), { recursive: true });
            fs.copyFileSync(from, to);
            count += 1;
        }
    };
    walk(src, dest);
    return count;
}

/**
 * Copy store evidence under `<runDir>/<label>/` before the profile is reset. `planSecrets` can be passed or is
 * read from the plan folder; it is written host-only to `plan-secrets.json` in this captured folder.
 */
export function captureEvidence({ home, dataDir, runDir, label = "captured", includeAgentFiles = true, planSecrets = undefined, clock = () => Date.now() } = {}) {
    const dest = path.join(path.resolve(runDir), label);
    fs.mkdirSync(dest, { recursive: true });
    const root = path.resolve(home);
    const agentmuxRoot = path.join(root, ".agentmux");
    const files = walkFiles(agentmuxRoot, 7, []).filter((file) => DB_FILE.test(path.basename(file)));
    const copied = [];
    for (const file of files) {
        const rel = path.relative(agentmuxRoot, file).replace(/\\/g, "/");
        const out = path.join(dest, "db", ...rel.split("/"));
        fs.mkdirSync(path.dirname(out), { recursive: true });
        try {
            fs.copyFileSync(file, out);
            copied.push(`db/${rel}`);
        } catch {
            // a sidecar may vanish between listing and copy; the main file is enough
        }
    }
    let agentFileCount = 0;
    if (includeAgentFiles) {
        for (const sub of ["shared/agents", "shared/history", "shared/providers"]) {
            const src = path.join(agentmuxRoot, ...sub.split("/"));
            if (fs.existsSync(src)) agentFileCount += copyTree(src, path.join(dest, "files", ...sub.split("/")));
        }
    }
    let secrets = planSecrets;
    if (secrets === undefined) {
        try {
            const state = readPlanState(dataDir ?? agentmuxRoot, { includeSecrets: true });
            secrets = state.secrets ?? null;
        } catch {
            secrets = null;
        }
    }
    if (secrets != null) {
        fs.writeFileSync(path.join(dest, "plan-secrets.json"), JSON.stringify(secrets, null, 2) + "\n");
        copied.push("plan-secrets.json");
    }
    const manifest = {
        label,
        capturedAt: new Date(clock()).toISOString(),
        dir: dest,
        dbFiles: copied.filter((f) => f.startsWith("db/")),
        agentFileCount,
        hasPlanSecrets: secrets != null,
    };
    fs.writeFileSync(path.join(dest, "capture.json"), JSON.stringify(manifest, null, 2) + "\n");
    return manifest;
}

/** List the files under a captured folder (for leak/canary scans), skipping host-only plan-secrets.json. */
export function capturedTextFiles(capturedDir, { includeSecrets = false, maxBytes = 12 * 1024 * 1024 } = {}) {
    const files = walkFiles(capturedDir, 8, []);
    const out = [];
    for (const file of files) {
        const base = path.basename(file);
        if (!includeSecrets && base === "plan-secrets.json") continue;
        if (base === "capture.json") continue;
        try {
            const stat = fs.statSync(file);
            if (stat.size > maxBytes) {
                out.push({ file, rel: path.relative(capturedDir, file).replace(/\\/g, "/"), text: "", tooLarge: true, bytes: stat.size });
                continue;
            }
            const buf = fs.readFileSync(file);
            out.push({ file, rel: path.relative(capturedDir, file).replace(/\\/g, "/"), text: buf.toString("latin1"), bytes: stat.size });
        } catch {
            // ignore
        }
    }
    return out;
}
