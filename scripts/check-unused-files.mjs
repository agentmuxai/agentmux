#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-unused-files: knip's two questions (do the npm dependencies match the imports, is every source file imported
// by something), asked about the files git tracks. knip reads the folder, so a scratch script nobody added to git
// failed it on a developer's clone and never in CI.
//
//   node scripts/check-unused-files.mjs
//
// An unused file is deleted, or, if it is run or loaded another way, named in knip.json.
import { execFileSync, spawnSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { isMain } from "./lib/is-main.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const KNIP = "node_modules/knip/bin/knip.js";

/** What is wrong, one line each: knip's JSON report less what it says about files git does not track. */
export function findings(report, tracked) {
    const out = (report.files ?? []).filter((f) => tracked.has(f)).map((f) => `unused file: ${f}`);
    for (const issue of report.issues ?? []) {
        if (!tracked.has(issue.file)) continue;
        for (const [kind, entries] of Object.entries(issue)) {
            if (!Array.isArray(entries)) continue;
            for (const e of entries.flat()) out.push(`${kind}: ${e.name ?? "?"} (${issue.file})`);
        }
    }
    return out;
}

function main() {
    const run = spawnSync(process.execPath, [KNIP, "--dependencies", "--files", "--no-progress", "--reporter", "json"], {
        cwd: ROOT,
        encoding: "utf8",
        maxBuffer: 64 * 1024 * 1024,
    });
    // The report is one line of JSON; a plugin may print its own lines around it.
    const line = (run.stdout ?? "").split("\n").find((l) => l.startsWith("{"));
    if (!line) {
        console.error(`check-unused-files: knip gave no report\n${run.stdout ?? ""}${run.stderr ?? run.error?.message ?? ""}`);
        process.exit(1);
    }
    const tracked = new Set(execFileSync("git", ["ls-files", "-z"], { cwd: ROOT, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 }).split("\0"));
    const found = findings(JSON.parse(line), tracked);
    for (const f of found) console.log(`FAIL ${f}`);
    if (found.length) process.exit(1);
    console.log("unused files and dependencies: none");
}

if (isMain(import.meta.url)) main();
