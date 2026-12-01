#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// LAB ONLY. Puts the census's reactive hook into a checkout, or takes it out again:
//   node scripts/perf/census/install.mjs            copy census/lab-census.ts to frontend/lab-census.ts and import it first in frontend/bootstrap.ts  // comment-hygiene: allow
//   node scripts/perf/census/install.mjs --remove   the reverse
// Run from the repo root. Idempotent. A tree with it installed must never be committed.

import { copyFileSync, existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const LINE = 'import "./lab-census";';
const here = dirname(fileURLToPath(import.meta.url));
const bootstrap = join("frontend", "bootstrap.ts");
const target = join("frontend", "lab-census.ts");

export function withImport(text) {
    return text.includes(LINE) ? text : `${LINE}\n${text}`;
}

export function withoutImport(text) {
    return text
        .split("\n")
        .filter((l) => l.trim() !== LINE)
        .join("\n");
}

function main() {
    if (!existsSync(bootstrap)) throw new Error("run this from the repository root (frontend/bootstrap.ts not found)");
    const text = readFileSync(bootstrap, "utf8");
    if (process.argv.includes("--remove")) {
        writeFileSync(bootstrap, withoutImport(text));
        rmSync(target, { force: true });
        console.log("census hook removed");
        return;
    }
    copyFileSync(join(here, "lab-census.ts"), target);
    writeFileSync(bootstrap, withImport(text));
    console.log("census hook installed: frontend/lab-census.ts, imported first in frontend/bootstrap.ts");
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) main();
