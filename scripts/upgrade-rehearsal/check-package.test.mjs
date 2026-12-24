// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { check } from "./check-package.mjs";

const SCRIPT = join(dirname(fileURLToPath(import.meta.url)), "check-package.mjs");
const dirs = [];
afterEach(() => {
    for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});
const sha = (s) => createHash("sha256").update(s).digest("hex");
function release(files, listed = files) {
    const dir = mkdtempSync(join(tmpdir(), "check-package-"));
    dirs.push(dir);
    for (const [name, text] of Object.entries(files)) writeFileSync(join(dir, name), text);
    writeFileSync(join(dir, "AgentMux-0.60.90-manifest.json"), JSON.stringify({ format: 1, version: "0.60.90", tag: "v0.60.90", files: Object.entries(listed).map(([name, text]) => ({ name, size: Buffer.byteLength(text), sha256: sha(text) })) }));
    return dir;
}
const PKG = "agentmux-headless-0.60.90-windows-x64.zip";

describe("check-package.mjs", () => {
    it("accepts the file the signed manifest names", () => {
        const dir = release({ [PKG]: "the package" });
        expect(check(dir, join(dir, PKG))).toEqual({ name: PKG, sha256: sha("the package"), version: "0.60.90" });
    });

    it("refuses a file that differs by a byte, one of another size, and one the manifest does not list", () => {
        const dir = release({ [PKG]: "the packagex" }, { [PKG]: "the package" });
        expect(() => check(dir, join(dir, PKG))).toThrow(/bytes; the signed manifest says/);
        const same = release({ [PKG]: "the packagE" }, { [PKG]: "the package" });
        expect(() => check(same, join(same, PKG))).toThrow(/not what the signed manifest names/);
        const other = release({ [PKG]: "the package", "other.zip": "x" }, { [PKG]: "the package" });
        expect(() => check(other, join(other, "other.zip"))).toThrow(/is not in AgentMux-0.60.90-manifest.json/);
    });

    it("needs exactly one manifest", () => {
        const dir = mkdtempSync(join(tmpdir(), "check-package-"));
        dirs.push(dir);
        writeFileSync(join(dir, PKG), "x");
        expect(() => check(dir, join(dir, PKG))).toThrow(/exactly one/);
    });

    it("exits 1 for a changed file and 0 for the right one, as the workflow runs it", () => {
        const dir = release({ [PKG]: "the package" });
        expect(spawnSync(process.execPath, [SCRIPT, dir, join(dir, PKG)]).status).toBe(0);
        writeFileSync(join(dir, PKG), "changed");
        const r = spawnSync(process.execPath, [SCRIPT, dir, join(dir, PKG)], { encoding: "utf8" });
        expect([r.status, r.stderr]).toEqual([1, expect.stringContaining("::error::")]);
        expect(spawnSync(process.execPath, [SCRIPT], { encoding: "utf8" }).status).toBe(2);
    });
});
