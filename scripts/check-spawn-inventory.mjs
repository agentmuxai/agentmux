#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The quick check of crates/common/tests/spawn_sites.json, the one list of the places that start a program: a start the
// list does not have is named here by file and line, with the row to add, before the Rust suites run. The two Rust tests
// that read the list (spawn_no_window_inventory in agentmux-common, spawn_site_coverage in srv-core) hold what each
// classification claims; this only holds the list to the source, finding starts the way they do.
//
//   node scripts/check-spawn-inventory.mjs

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const LIST = "crates/common/tests/spawn_sites.json";
const CRATES = ["bashwrap", "cef", "common", "launcher", "srv", "srv-core", "tray"];
const SERVER = ["crates/srv/", "crates/srv-core/"];
const MARKERS = ["CommandBuilder::new", "process::Command::new", "Command::new("];
// Names the markers to define the sanitizers; starts nothing.
const SKIP = ["crates/srv-core/src/backend/pane_env.rs"];

/** Whether the line starts a program: a comment does not, and neither does `AgentCommand::new(`. */
export function lineStarts(line) {
    if (line.trimStart().startsWith("//")) return false;
    return MARKERS.some((marker) => {
        for (let at = line.indexOf(marker); at >= 0; at = line.indexOf(marker, at + marker.length)) {
            if (at === 0 || !/[\p{L}\p{N}_]/u.test(line[at - 1])) return true;
        }
        return false;
    });
}

/** The text between `new(` and the first `,` or `)`. */
export function programOf(line) {
    const at = line.indexOf("new(");
    if (at < 0) return "?";
    return line.slice(at + 4).split(/[,)]/, 1)[0].trim();
}

const rustFiles = (dir) =>
    existsSync(dir)
        ? readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
              const path = join(dir, e.name);
              return e.isDirectory() ? rustFiles(path) : e.name.endsWith(".rs") ? [path] : [];
          })
        : [];

/** Every start in the source under `root`: `file\0program` to the lines it is on. */
export function starts(root) {
    const found = new Map();
    for (const crate of CRATES) {
        const src = join(root, "crates", crate, "src");
        for (const path of rustFiles(src)) {
            const file = path.slice(root.length + 1).replaceAll("\\", "/");
            if (SKIP.includes(file)) continue;
            readFileSync(path, "utf8")
                .split("\n")
                .forEach((line, i) => {
                    if (!lineStarts(line)) return;
                    const key = `${file}\0${programOf(line)}`;
                    found.set(key, [...(found.get(key) ?? []), i + 1]);
                });
        }
    }
    return found;
}

const rowText = (row) => `[${row.map((v) => JSON.stringify(v)).join(", ")}],`;

/** What is wrong between the list and the source, one message each. */
export function check(root) {
    const lines = readFileSync(join(root, LIST), "utf8").split("\n");
    const rows = JSON.parse(lines.join("\n"));
    const listLine = (row) => lines.findIndex((l) => l.includes(`[${JSON.stringify(row[0])}, ${JSON.stringify(row[1])},`)) + 1;
    const problems = [];
    const listed = new Map();
    for (const row of rows) {
        const [file, program, , window, environment] = row;
        const key = `${file}\0${program}`;
        if (listed.has(key)) problems.push(`${LIST}:${listLine(row)}: a second row for ${file}, ${program}`);
        listed.set(key, row);
        const server = SERVER.some((c) => file.startsWith(c));
        if (row.length !== 5 || !window || (server ? !environment : environment !== null)) {
            problems.push(`${LIST}:${listLine(row)}: ${file}, ${program} needs a window classification, and an environment one in crates/srv and crates/srv-core only (null elsewhere)`);
        }
    }

    const found = starts(root);
    for (const [key, at] of found) {
        const [file, program] = key.split("\0");
        const row = listed.get(key);
        if (!row) {
            const environment = SERVER.some((c) => file.startsWith(c)) ? "<environment classification>" : null;
            const add = rowText([file, program, at.length, "<window classification>", environment]);
            problems.push(`${file}:${at.join(",")}: starts a program that ${LIST} does not list. Add the row\n    ${add}`);
        } else if (row[2] !== at.length) {
            problems.push(
                `${file}:${at.join(",")}: ${at.length} starts of ${program}, but ${LIST}:${listLine(row)} says ${row[2]}. Make the row\n    ${rowText([file, program, at.length, row[3], row[4]])}`,
            );
        }
    }
    for (const [key, row] of listed) {
        if (!found.has(key)) problems.push(`${LIST}:${listLine(row)}: ${row[0]} no longer starts ${row[1]}. Take the row out`);
    }
    return problems;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
    const root = join(dirname(fileURLToPath(import.meta.url)), "..");
    const problems = check(root);
    for (const problem of problems) console.log(problem);
    if (problems.length) {
        console.log(`::error::the list of places that start a program does not match the source (${problems.length}). The classifications are explained in the two tests that read ${LIST}.`);
        process.exit(1);
    }
    console.log("the list of places that start a program matches the source");
}
