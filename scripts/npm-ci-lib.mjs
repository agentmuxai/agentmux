// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// `npm ci` for `task init` and `task dev`, except when `node_modules` is a link.
//
// `npm ci` empties `node_modules` before it installs. When that folder is a symlink or a Windows junction to another
// clone's `node_modules` (a second clone sharing the first one's packages), the emptying follows the link and removes
// the packages of the clone it points at: one such run took a clone from 533 packages to 159 and left both clones
// unable to build or test until `npm install` ran in the target. So with a link this prints one line and exits 0, and
// the clone keeps using the packages the link points at.
//
// The logic is here so a test can import it; `scripts/npm-ci.mjs` is the command (`node scripts/npm-ci.mjs`) and holds
// no logic: a check that the file is the entry point compares URLs that differ when the clone is reached through a
// link, and then the command silently does nothing.
//
// Node reports a junction as a symlink to `lstat`, so one test covers both.

import { spawnSync } from "node:child_process";
import { lstatSync, realpathSync } from "node:fs";
import { join } from "node:path";

/** Where `<dir>/node_modules` leads when it is a symlink or junction (`"nowhere"` when the link is broken), else `null`. */
export function linkedModules(dir) {
    const modules = join(dir, "node_modules");
    let stat;
    try {
        stat = lstatSync(modules);
    } catch {
        return null;
    }
    if (!stat.isSymbolicLink()) return null;
    try {
        return realpathSync(modules);
    } catch {
        return "nowhere";
    }
}

/** The one line printed when `npm ci` is skipped. */
export function skipLine(target) {
    const where = target === "nowhere" ? "a link that points nowhere" : `a link to ${target}`;
    return `npm ci skipped: node_modules is ${where}, and npm ci empties it first, which would wipe that folder. Run npm ci in the clone it points at, or remove the link here (rmdir node_modules) to install a copy.`;
}

const npmCi = () => spawnSync("npm", ["ci"], { stdio: "inherit", shell: process.platform === "win32" }).status ?? 1;

/** Runs `npm ci` in `cwd`, or says why not. Returns the exit code. */
export function run({ cwd = process.cwd(), runNpm = npmCi, log = (line) => console.error(line) } = {}) {
    const target = linkedModules(cwd);
    if (target != null) {
        log(skipLine(target));
        return 0;
    }
    return runNpm();
}
