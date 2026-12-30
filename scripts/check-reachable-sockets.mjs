#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The quick check of scripts/reachable-sockets.json, the list of the places in the Rust source that open a socket at an
// address that isn't plainly this computer's own (127.0.0.1). Windows Firewall asks the person at the screen about a
// program that listens to other computers, and each build of the tests is a new program to it: a test that opens such a
// socket on every run makes the question come back for good.
//
// A place the list does not have fails here, by file and line, with what to do:
//   - in a test, use 127.0.0.1; one that needs the real network returns early without `test_support::real_network()`
//     (AGENTMUX_TEST_NETWORK=1, which CI sets);
//   - in the app, call `lan::reachable::opening(..)` right before it, which stops a test that gets there without the
//     switch;
//   - then add the row, with why it is all right.
//
//   node scripts/check-reachable-sockets.mjs

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const LIST = "scripts/reachable-sockets.json";
/** `guarded`: `opening(..)` comes right before it. `switched`: a test behind the switch. `local`: this computer only, by a name the check can't read. `outbound`: it only sends. `app`: no test gets there. `other`: not a socket. */
export const KINDS = ["guarded", "switched", "ignored", "local", "outbound", "app", "other"];
const OPENS = [/(\w+(?:::\w+)*)::bind\(/, /\b(\w+(?:\.\w+)*)\.bind\(/, /\b((?:\w+::)*ServiceDaemon)::new\(/];
const THIS_COMPUTER = /127\.0\.0\.1|127, 0, 0, 1|LOCALHOST|localhost|\[?::1\]?["\]]/;
const NO_NETWORK = /\bUnix(Listener|Datagram|Stream)\b/;

/** The call on the line that opens a socket somewhere other than plainly on this computer, or null. */
export function opensOn(line) {
    if (line.trimStart().startsWith("//") || THIS_COMPUTER.test(line) || NO_NETWORK.test(line)) return null;
    for (const re of OPENS) {
        const m = re.exec(line);
        if (m) return m[0].slice(0, -1);
    }
    return null;
}

const rustFiles = (dir) =>
    existsSync(dir)
        ? readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
              if (e.name === "target") return [];
              const path = join(dir, e.name);
              return e.isDirectory() ? rustFiles(path) : e.name.endsWith(".rs") ? [path] : [];
          })
        : [];

/** Every such place under `root`: `file\0call` to the lines it is on. */
export function places(root) {
    const found = new Map();
    for (const path of rustFiles(join(root, "crates"))) {
        const file = path.slice(root.length + 1).replaceAll("\\", "/");
        readFileSync(path, "utf8")
            .split("\n")
            .forEach((line, i) => {
                const call = opensOn(line);
                if (!call) return;
                const key = `${file}\0${call}`;
                found.set(key, [...(found.get(key) ?? []), i + 1]);
            });
    }
    return found;
}

/** What is wrong with the list under `root`, one line each. */
export function check(root) {
    const rows = JSON.parse(readFileSync(join(root, LIST), "utf8")).places;
    const found = places(root);
    const problems = [];
    const listed = new Set();
    for (const [file, call, count, kind, why] of rows) {
        const key = `${file}\0${call}`;
        if (listed.has(key)) problems.push(`${LIST}: ${file} ${call} is there twice`);
        listed.add(key);
        if (!KINDS.includes(kind) || !why) problems.push(`${LIST}: ${file} ${call} needs a kind (${KINDS.join(", ")}) and a reason`);
        const lines = found.get(key) ?? [];
        if (lines.length !== count) problems.push(`${file}: ${call} is there ${lines.length} times (${lines.map((l) => `line ${l}`).join(", ") || "none"}), the list says ${count}`);
    }
    for (const [key, lines] of found) {
        if (listed.has(key)) continue;
        const [file, call] = key.split("\0");
        problems.push(`${file}:${lines[0]}: ${call} may open a socket other computers can reach, and ${LIST} doesn't have it. In a test use 127.0.0.1, or the switch (test_support::real_network); in the app call lan::reachable::opening first. Then add ["${file}", "${call}", ${lines.length}, "<kind>", "<why>"]`);
    }
    return problems;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    const problems = check(join(dirname(fileURLToPath(import.meta.url)), ".."));
    for (const p of problems) console.error(p);
    if (problems.length) process.exit(1);
    console.log("every place that may open a socket to other computers is on the list");
}
