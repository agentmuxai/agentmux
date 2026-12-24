#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-data-dir.mjs — every name the Rust code puts under a version's data folder
// (`channels/<channel>/versions/<version>/data/`) has an answer in scripts/data-dir.json for what an
// update does with it. That folder is one version's: what is left in it is gone for the next version,
// and deleted when the old version is cleaned up.
//
//   node scripts/check-data-dir.mjs            gate (what CI runs)
//   node scripts/check-data-dir.mjs --list     the names found and where
//
// The answers: `carried` (copied by migrations/carry_forward.rs, which must name it), `adopted`
// (moved over by backend/old_versions.rs), `kept` (a person's work: not copied, so backend/agent_folders.rs,
// which must name it, keeps the old version that holds it) or `left` (remade, temporary or a log, so losing
// it costs nothing). `why` says which.
//
// What is found: a `.join(…)` straight after the data folder (`get_mux_data_dir()`, `data_dir`,
// `data_home`, `data_root`), with a string, a `format!` with a fixed start, or a constant. A name
// joined through another variable is not found: give such a path one of those names, or add its entry
// with `"unseen": true`. Test files and inline `#[cfg(test)]` modules are not scanned.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const MANIFEST = "scripts/data-dir.json";
const CARRY_RS = "crates/srv-core/src/migrations/carry_forward.rs";
const KEEP_RS = "crates/srv-core/src/backend/agent_folders.rs";
const ANSWERS = ["carried", "adopted", "kept", "left"];
const JOIN =
    /(?:\b(?:get_mux_data_dir|get_data_dir)\(\)|\b(?:data_dir|data_home|data_root)\b(?:\(\))?)\s*\.join\(\s*(?:"([^"]+)"|&?format!\(\s*"([^"{]+)|&?((?:[a-z_]+::)*[A-Z][A-Z0-9_]+)\b)/g;
const CONST = /\bconst\s+([A-Z][A-Z0-9_]*)\s*:\s*&(?:'static\s+)?str\s*=\s*"([^"]*)"/g;

function walk(dir, out) {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
        if (e.name === "target" || e.name === "node_modules" || e.name.startsWith(".")) continue;
        const p = path.join(dir, e.name);
        if (e.isDirectory()) walk(p, out);
        else if (e.name.endsWith(".rs")) out.push(p);
    }
}

const isTest = (rel) => /(_tests?\.rs|\/tests?\.rs|\/tests?\/|\/testdata\/)/.test(rel);

/** `text` without comment lines and without inline `#[cfg(test)] mod` blocks (closed by a `}` at column 0). */
export function codeOf(text) {
    const lines = text.replace(/\r\n/g, "\n").split("\n");
    const kept = [];
    let inTests = false;
    for (const [i, line] of lines.entries()) {
        if (inTests) {
            inTests = line.trimEnd() !== "}";
            continue;
        }
        if (/^#\[cfg\(.*\btest\b.*\)\]\s*$/.test(line) && /^(pub(\([a-z]+\))? )?mod \w+ \{/.test(lines[i + 1] ?? "")) {
            inTests = true;
            continue;
        }
        if (!line.trimStart().startsWith("//")) kept.push(line);
    }
    return kept.join("\n");
}

/** The constants of `text`: name to value. */
function constsOf(text) {
    return new Map([...text.matchAll(CONST)].map((m) => [m[1], m[2]]));
}

/**
 * The names joined to the data folder in `files` (`[{ rel, text }]`): `name` → the files that do it. A constant written
 * with its module (`incidents::FILE_NAME`) is read in that module's file; another in its own file, else wherever it is
 * defined with one value only. One that can't be told is under `?CONSTANT`.
 */
export function namesIn(files) {
    const everywhere = new Map();
    const own = new Map();
    for (const { rel, text } of files) {
        const consts = constsOf(text);
        own.set(rel, consts);
        for (const [name, value] of consts) {
            if (!everywhere.has(name)) everywhere.set(name, new Set());
            everywhere.get(name).add(value);
        }
    }
    const found = new Map();
    for (const { rel, text } of files) {
        for (const m of codeOf(text).matchAll(JOIN)) {
            let name = m[1];
            if (m[2] !== undefined) name = `${m[2]}*`;
            if (m[3] !== undefined) {
                const parts = m[3].split("::");
                const id = parts.pop();
                const module = parts.pop();
                const inModule = module && [...own].find(([f, c]) => (f.endsWith(`/${module}.rs`) || f.endsWith(`/${module}/mod.rs`)) && c.has(id));
                const values = everywhere.get(id);
                name = inModule?.[1].get(id) ?? own.get(rel).get(id) ?? (values?.size === 1 ? [...values][0] : `?${id}`);
            }
            if (!found.has(name)) found.set(name, new Set());
            found.get(name).add(rel);
        }
    }
    return found;
}

/** What is wrong, as lines; none when every name has its answer. */
export function problemsOf(found, entries, carrySource, keepSource = "") {
    const problems = [];
    const listed = new Map();
    for (const e of entries) {
        if (!e.name || !ANSWERS.includes(e.answer) || !e.why) {
            problems.push(`${MANIFEST}: the entry ${JSON.stringify(e.name ?? e)} needs name, answer (${ANSWERS.join(", ")}) and why`);
            continue;
        }
        if (listed.has(e.name)) problems.push(`${MANIFEST}: "${e.name}" is listed twice`);
        listed.set(e.name, e);
        if (e.answer === "carried" && !carrySource.includes(`"${e.name}"`)) {
            problems.push(`"${e.name}" is listed as carried, and ${CARRY_RS} does not name it`);
        }
        if (e.answer === "kept" && !keepSource.includes(`"${e.name}"`)) {
            problems.push(`"${e.name}" is listed as kept, and ${KEEP_RS} does not name it`);
        }
        if (!e.unseen && !found.has(e.name)) problems.push(`${MANIFEST}: nothing puts "${e.name}" under the data folder any more`);
    }
    for (const [name, files] of found) {
        if (!listed.has(name)) {
            problems.push(`"${name}" is kept under a version's data folder (${[...files].sort().join(", ")}) with no answer in ${MANIFEST}: an update would leave it behind`);
        }
    }
    return problems;
}

function main() {
    const paths = [];
    walk(path.join(root, "crates"), paths);
    const files = paths
        .map((p) => ({ rel: path.relative(root, p).split(path.sep).join("/"), path: p }))
        .filter(({ rel }) => !isTest(rel))
        .map(({ rel, path: p }) => ({ rel, text: fs.readFileSync(p, "utf8") }));
    const found = namesIn(files);
    if (process.argv.includes("--list")) {
        for (const [name, users] of [...found].sort()) console.log(`${name}  ${[...users].sort().join(" ")}`);
        return;
    }
    const { entries } = JSON.parse(fs.readFileSync(path.join(root, MANIFEST), "utf8"));
    const source = (rel) => fs.readFileSync(path.join(root, rel), "utf8");
    const problems = problemsOf(found, entries, source(CARRY_RS), source(KEEP_RS));
    if (problems.length) {
        console.error(`ERROR: check-data-dir:\n  ${problems.join("\n  ")}`);
        process.exit(1);
    }
    console.log(`check-data-dir: ok. ${found.size} names under the data folder, each with an answer (${entries.length} entries).`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
