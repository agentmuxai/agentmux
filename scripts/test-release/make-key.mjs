#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// make-key.mjs: the key of one test run of a test-only build (the `test-release-source` feature).
//
//   node scripts/test-release/make-key.mjs --out <folder outside any repository> --thumbprint <the run's certificate, 40 hex digits>
//
// Writes `release-key.bin` (give its path to the build as AGENTMUX_TEST_RELEASE_KEY_FILE: the key and the certificate's thumbprint, which
// the build pins) and `release-private.pem` (for make-release.mjs). Make the run's signing certificate first. A new key each time. Neither
// file belongs in a repository, and the private one is deleted when the run is over.

import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { makeKey } from "./lib.mjs";

const at = process.argv.indexOf("--out");
if (at < 0 || !process.argv[at + 1]) {
    console.error("make-key: --out <folder> is required");
    process.exit(2);
}
const out = resolve(process.argv[at + 1]);
const thumbAt = process.argv.indexOf("--thumbprint");
let made;
try {
    made = makeKey(process.argv[thumbAt + 1]);
} catch (e) {
    console.error(`make-key: --thumbprint: ${e.message}`);
    process.exit(2);
}
mkdirSync(out, { recursive: true });
const { keyFile, privatePem } = made;
writeFileSync(join(out, "release-key.bin"), keyFile);
writeFileSync(join(out, "release-private.pem"), privatePem, { mode: 0o600 });
console.log(`made ${join(out, "release-key.bin")} and ${join(out, "release-private.pem")}`);
