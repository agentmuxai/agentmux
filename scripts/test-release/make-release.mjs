#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// make-release.mjs: a local signed release for a test-only build (the `test-release-source` feature).
//
//   node scripts/test-release/make-release.mjs --origin http://127.0.0.1:47391 --private-key <release-private.pem> --out <folder> <package> [<package>...]
//
// Each package is `agentmux-headless-<version>-<os>-<arch>.zip|.tar.gz`, all of one version. Writes the release folder `serve.mjs` serves:
// the packages and the signed envelope, signature and manifest, and the release JSON the update check reads. Another version's release
// is added by running it again with the same --out; the newest is what the check finds.

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { makeRelease, packageVersion, readPackage, SOURCE_PATH } from "./lib.mjs";

const args = process.argv.slice(2);
const flag = (name) => {
    const i = args.indexOf(name);
    return i >= 0 ? args[i + 1] : undefined;
};
const flagValues = new Set(["--origin", "--private-key", "--out"].map(flag));
const packages = args.filter((a, i) => !a.startsWith("--") && !flagValues.has(a) && !args[i - 1]?.startsWith("--")).map(readPackage);
const [origin, keyPath, out] = [flag("--origin"), flag("--private-key"), flag("--out")];
if (!origin || !keyPath || !out || packages.length === 0) {
    console.error("make-release: --origin, --private-key, --out and at least one package are required");
    process.exit(2);
}
const version = packageVersion(packages[0].name);
if (!version) {
    console.error(`make-release: ${packages[0].name} is not an agentmux-headless-<version>-<os>-<arch> package`);
    process.exit(2);
}
const made = makeRelease({ version, packages, privatePem: readFileSync(keyPath), origin });
const root = join(resolve(out), SOURCE_PATH);
const downloads = join(root, "web", "releases", "download", made.tag);
mkdirSync(downloads, { recursive: true });
mkdirSync(join(root, "api", "releases"), { recursive: true });
mkdirSync(join(root, "raw", made.tag), { recursive: true });
for (const f of made.files) writeFileSync(join(downloads, f.name), f.bytes);
writeFileSync(join(root, "api", "releases", "latest"), JSON.stringify(made.release, null, 2));
writeFileSync(join(root, "raw", made.tag, "UPGRADE_FLOOR"), made.floorFile);
console.log(`made ${made.tag} (${made.files.length} files) in ${root}`);
