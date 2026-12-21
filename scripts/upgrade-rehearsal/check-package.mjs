#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// check-package.mjs: a file is the one a signed manifest names, byte for byte.
//
//   node scripts/upgrade-rehearsal/check-package.mjs <folder with AgentMux-<version>-manifest.json> <file>
//
// The Windows slice of the pre-publish upgrade rehearsal collects only the Windows Headless package of the run, not every file, so it
// proves it rehearsed the file that is published through the signed manifest instead of the digest list of the Linux slice: this job
// checks the package against the manifest (whose signature the job checks with release-manifest.mjs verify), and `publish` checks all
// the files it uploads against the same manifest ("Check the files that are published"). Same manifest, same bytes.

import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { basename, join } from "node:path";
import { isMain } from "../lib/is-main.mjs";

/** The manifest's entry for `file` if the file's size and SHA-256 are the entry's; throws with the difference otherwise. */
export function check(dir, file) {
    const manifests = readdirSync(dir).filter((n) => /^AgentMux-\d+\.\d+\.\d+-manifest\.json$/.test(n));
    if (manifests.length !== 1) throw new Error(`${dir} must hold exactly one AgentMux-<version>-manifest.json (it holds ${manifests.length})`);
    const manifest = JSON.parse(readFileSync(join(dir, manifests[0]), "utf8"));
    const name = basename(file);
    const entry = (manifest.files ?? []).find((f) => f.name === name);
    if (!entry) throw new Error(`${name} is not in ${manifests[0]}`);
    const bytes = readFileSync(file);
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    if (bytes.length !== entry.size) throw new Error(`${name} is ${bytes.length} bytes; the signed manifest says ${entry.size}`);
    if (sha256 !== entry.sha256) throw new Error(`${name} is not what the signed manifest names (sha256 ${sha256}, the manifest says ${entry.sha256})`);
    return { name, sha256, version: manifest.version };
}

if (isMain(import.meta.url)) {
    const [dir, file] = process.argv.slice(2);
    if (!dir || !file) {
        console.error("usage: check-package.mjs <manifest folder> <file>");
        process.exit(2);
    }
    try {
        const r = check(dir, file);
        console.log(`${r.name} is what the signed manifest of ${r.version} names (sha256 ${r.sha256})`);
    } catch (e) {
        console.error(`::error::${e.message}`);
        process.exit(1);
    }
}
