// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { linkedModules, run, skipLine } from "./npm-ci-lib.mjs";

const here = dirname(fileURLToPath(import.meta.url));

let tmp;
beforeEach(() => {
    tmp = mkdtempSync(join(tmpdir(), "npm-ci-"));
});
afterEach(() => rmSync(tmp, { recursive: true, force: true }));

/** Two clones: `first` with real packages, and `second` whose node_modules is a junction (a symlink off Windows) to them. */
function twoClones() {
    const first = join(tmp, "first");
    const second = join(tmp, "second");
    mkdirSync(join(first, "node_modules", "left-pad"), { recursive: true });
    writeFileSync(join(first, "node_modules", "left-pad", "index.js"), "module.exports = 1;");
    mkdirSync(second);
    symlinkSync(join(first, "node_modules"), join(second, "node_modules"), "junction");
    return { first, second };
}

describe("linkedModules", () => {
    it("is null with no node_modules and with a real one", () => {
        expect(linkedModules(tmp)).toBeNull();
        mkdirSync(join(tmp, "node_modules"));
        expect(linkedModules(tmp)).toBeNull();
    });

    it("says where a junction or symlink leads", () => {
        const { first, second } = twoClones();
        expect(linkedModules(second)).toBe(realpathSync(join(first, "node_modules")));
    });

    it("says nowhere for a link whose target is gone", () => {
        const { first, second } = twoClones();
        rmSync(join(first, "node_modules"), { recursive: true });
        expect(linkedModules(second)).toBe("nowhere");
    });
});

describe("run", () => {
    it("does not run npm ci when node_modules is a link, and says so in one line", () => {
        const { first, second } = twoClones();
        const lines = [];
        let ran = 0;
        const code = run({ cwd: second, runNpm: () => (ran++, 0), log: (l) => lines.push(l) });
        expect(code).toBe(0);
        expect(ran).toBe(0);
        expect(lines).toHaveLength(1);
        expect(lines[0]).toBe(skipLine(realpathSync(join(first, "node_modules"))));
        expect(lines[0]).not.toContain("\n");
    });

    it("runs npm ci for a real node_modules, and for none, and passes its exit code on", () => {
        mkdirSync(join(tmp, "node_modules"));
        expect(run({ cwd: tmp, runNpm: () => 0, log: () => {} })).toBe(0);
        expect(run({ cwd: tmp, runNpm: () => 7, log: () => {} })).toBe(7);
        rmSync(join(tmp, "node_modules"), { recursive: true });
        let ran = 0;
        run({ cwd: tmp, runNpm: () => (ran++, 0), log: () => {} });
        expect(ran).toBe(1);
    });

    it("leaves the packages the link points at alone when the script itself is run in the linked clone", () => {
        const { first, second } = twoClones();
        const script = join(here, "npm-ci.mjs");
        const r = spawnSync(process.execPath, [script], { cwd: second, encoding: "utf8" });
        expect(r.status).toBe(0);
        expect(r.stderr).toContain("npm ci skipped: node_modules is a link to");
        expect(readFileSync(join(first, "node_modules", "left-pad", "index.js"), "utf8")).toBe("module.exports = 1;");
    });

    it("says the same when the scripts folder is reached through a link (a clone under a junction)", () => {
        const { second } = twoClones();
        const viaLink = join(tmp, "scripts-link");
        symlinkSync(here, viaLink, "junction");
        const r = spawnSync(process.execPath, [join(viaLink, "npm-ci.mjs")], { cwd: second, encoding: "utf8" });
        expect(r.status).toBe(0);
        expect(r.stderr).toContain("npm ci skipped: node_modules is a link to");
    });
});

describe("the Taskfile", () => {
    const taskfile = readFileSync(join(here, "..", "Taskfile.yml"), "utf8");

    it("never runs a bare npm ci, so the guard cannot be bypassed by a new step", () => {
        const bare = taskfile.split("\n").filter((l) => /^\s*(-\s+|cmd:\s+)npm ci\s*$/.test(l));
        expect(bare).toEqual([]);
    });

    it("installs through the guard in `init` and in `npm:install`", () => {
        const block = (name) => {
            const start = taskfile.indexOf(`\n    ${name}:\n`);
            expect(start).toBeGreaterThan(-1);
            const next = taskfile.slice(start + 1).search(/\n    [A-Za-z0-9:*_-]+:\n/);
            return taskfile.slice(start, next < 0 ? undefined : start + 1 + next);
        };
        expect(block("init")).toContain("node scripts/npm-ci.mjs");
        expect(block("npm:install")).toContain("node scripts/npm-ci.mjs");
        expect(existsSync(join(here, "npm-ci.mjs"))).toBe(true);
    });
});
