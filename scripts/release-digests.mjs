#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// release-digests.mjs: the SHA-256 of every file of a release folder (`dist-flat/`), one `<digest>  <name>` line each, sorted by name.
//
//   node scripts/release-digests.mjs <folder>                    print the list
//   node scripts/release-digests.mjs <folder> --expect <file>    compare it with a list made before (the rehearsal's); exit 1, naming each
//                                                                difference, when the files are not exactly those
//
// The pre-publish upgrade rehearsal (docs/specs/SPEC_PRE_PUBLISH_UPGRADE_REHEARSAL_2026_12_19.md, section 4.2) writes the list of the files
// it rehearsed with, and `publish` compares it with the very folder it uploads from, so a rehearsal proves the files that go out and not
// a look-alike set. A folder inside the folder, or a file that is not a plain file, is an error: a release is a flat list of files.

import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { isMain } from "./lib/is-main.mjs";

/** `{name, sha256}` for each file of `dir`, sorted by name (byte order, as `LC_ALL=C sort`). */
export function digests(dir) {
    const entries = readdirSync(dir, { withFileTypes: true });
    const bad = entries.find((e) => !e.isFile());
    if (bad) throw new Error(`${join(dir, bad.name)} is not a plain file: a release folder is a flat list of files`);
    if (entries.length === 0) throw new Error(`no files in ${dir}`);
    return entries
        .map((e) => e.name)
        .sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)))
        .map((name) => ({ name, sha256: createHash("sha256").update(readFileSync(join(dir, name))).digest("hex") }));
}

/** The list as text: `<digest>  <name>` per line, with a final newline. */
export function format(list) {
    return list.map((f) => `${f.sha256}  ${f.name}\n`).join("");
}

/** The text of a list read back, as `{name, sha256}` (blank lines ignored); throws on a line that is not one. */
export function parse(text) {
    return text
        .split("\n")
        .map((l) => l.trimEnd())
        .filter(Boolean)
        .map((line) => {
            const m = /^([0-9a-f]{64}) {2}(.+)$/.exec(line);
            if (!m) throw new Error(`not a digest line: ${line.slice(0, 80)}`);
            return { name: m[2], sha256: m[1] };
        });
}

/** What differs between the files of the folder (`have`) and the list that was rehearsed (`want`), one sentence each; empty when none. */
export function differences(have, want) {
    const out = [];
    const wanted = new Map(want.map((f) => [f.name, f.sha256]));
    const seen = new Set();
    for (const f of have) {
        seen.add(f.name);
        if (!wanted.has(f.name)) out.push(`${f.name} was not rehearsed`);
        else if (wanted.get(f.name) !== f.sha256) out.push(`${f.name} is not the file that was rehearsed (${f.sha256} against ${wanted.get(f.name)})`);
    }
    for (const f of want) if (!seen.has(f.name)) out.push(`${f.name} was rehearsed but is not in the folder`);
    return out;
}

if (isMain(import.meta.url)) {
    const [dir, flag, expectFile] = process.argv.slice(2);
    if (!dir || (flag !== undefined && (flag !== "--expect" || !expectFile))) {
        console.error("usage: release-digests.mjs <folder> [--expect <file>]");
        process.exit(2);
    }
    try {
        const have = digests(dir);
        if (flag === undefined) {
            process.stdout.write(format(have));
        } else {
            const diff = differences(have, parse(readFileSync(expectFile, "utf8")));
            if (diff.length) {
                for (const d of diff) console.error(`::error::${d}`);
                process.exit(1);
            }
            console.log(`the ${have.length} files of ${dir} are exactly the ones that were rehearsed`);
        }
    } catch (e) {
        console.error(`::error::${e.message}`);
        process.exit(1);
    }
}
