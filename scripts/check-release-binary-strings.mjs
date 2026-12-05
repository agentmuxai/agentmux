#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// check-release-binary-strings.mjs: a shipped program carries no test-only switch.
//
// Some checks of the Windows service's installer can be skipped by a test run of a debug build, through a variable that only a debug
// build reads (the code is compiled for debug assertions alone, so a release build does not contain it). This proves it on what
// is shipped: each program given is read, and the build fails if the name of any such variable is in it, as text of either width
// (a Rust string is UTF-8, a Windows API's is UTF-16).
//
//   node scripts/check-release-binary-strings.mjs <program> [<program> ...]
//
// The names are in TEST_ONLY_NAMES. A name is added here with the code that reads it.

import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

/** The variables only a test run of a debug build reads. */
export const TEST_ONLY_NAMES = [
    "AGENTMUX_TEST_SKIP_ABOVE_CHECK",
    "AGENTMUX_TEST_SKIP_SIGNATURE_CHECK",
    // A test-only release source (the `test-release-source` feature): its addresses carry the first, and its programs expect the second.
    "agentmux-test-release-source",
    "AgentMux Test Only",
];

/** The names of `names` that `bytes` contains, as UTF-8 (ASCII) or as UTF-16LE text. */
export function foundIn(bytes, names = TEST_ONLY_NAMES) {
    const buffer = Buffer.isBuffer(bytes) ? bytes : Buffer.from(bytes);
    return names.filter((name) => buffer.includes(Buffer.from(name, "utf8")) || buffer.includes(Buffer.from(name, "utf16le")));
}

function main(files) {
    if (files.length === 0) {
        console.error("check-release-binary-strings: no program given");
        return 2;
    }
    const bad = [];
    for (const file of files) {
        for (const name of foundIn(readFileSync(file))) {
            bad.push(`${file} contains ${name}`);
        }
    }
    if (bad.length > 0) {
        console.error(`check-release-binary-strings: a shipped program carries a test-only switch:\n  ${bad.join("\n  ")}`);
        return 1;
    }
    console.log(`check-release-binary-strings: ok (${files.length} program(s) carry none of ${TEST_ONLY_NAMES.length} test-only names)`);
    return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    process.exit(main(process.argv.slice(2)));
}
