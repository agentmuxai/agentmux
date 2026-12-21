// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// release-digests.mjs: the list the pre-publish rehearsal hands to `publish`, and the comparison that stops a publish of other files.
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { differences, digests, format, parse } from "./release-digests.mjs";

const SCRIPT = join(dirname(fileURLToPath(import.meta.url)), "release-digests.mjs");
const sha = (s) => createHash("sha256").update(s).digest("hex");
const dirs = [];
afterEach(() => {
    for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});
const folder = (files) => {
    const dir = mkdtempSync(join(tmpdir(), "digests-"));
    dirs.push(dir);
    for (const [name, text] of Object.entries(files)) writeFileSync(join(dir, name), text);
    return dir;
};
const run = (...args) => {
    const r = spawnSync(process.execPath, [SCRIPT, ...args], { encoding: "utf8" });
    return { status: r.status, out: r.stdout, err: r.stderr };
};

describe("release-digests.mjs", () => {
    it("lists every file with its SHA-256, sorted by name in byte order", () => {
        const dir = folder({ b: "two", Z: "upper", a: "one" });
        expect(format(digests(dir))).toBe(`${sha("upper")}  Z\n${sha("one")}  a\n${sha("two")}  b\n`);
    });

    it("reads its own list back", () => {
        const list = digests(folder({ x: "1", "name with spaces.txt": "2" }));
        expect(parse(format(list))).toEqual(list);
        expect(() => parse("not a digest\n")).toThrow(/not a digest line/);
    });

    it("finds no difference in the same files, and names a changed, an extra and a missing one", () => {
        const rehearsed = digests(folder({ a: "1", b: "2", c: "3" }));
        expect(differences(rehearsed, rehearsed)).toEqual([]);
        const published = digests(folder({ a: "1", b: "2 changed by a byte", d: "extra" }));
        expect(differences(published, rehearsed)).toEqual([
            expect.stringContaining("b is not the file that was rehearsed"),
            "d was not rehearsed",
            "c was rehearsed but is not in the folder",
        ]);
    });

    it("refuses a folder that holds a folder, and an empty one", () => {
        const dir = folder({ a: "1" });
        mkdirSync(join(dir, "sub"));
        expect(() => digests(dir)).toThrow(/not a plain file/);
        expect(() => digests(folder({}))).toThrow(/no files/);
    });

    it("exits 0 for the same files and 1 when one differs by a byte, as publish runs it", () => {
        const dir = folder({ "pkg.tar.gz": "package", "manifest.json": "{}" });
        const listing = run(dir);
        expect(listing.status).toBe(0);
        const list = folder({ "rehearsed.txt": listing.out });
        const same = run(dir, "--expect", join(list, "rehearsed.txt"));
        expect([same.status, same.out]).toEqual([0, expect.stringContaining("exactly the ones that were rehearsed")]);
        writeFileSync(join(dir, "pkg.tar.gz"), "packagex");
        const changed = run(dir, "--expect", join(list, "rehearsed.txt"));
        expect(changed.status).toBe(1);
        expect(changed.err).toContain("::error::pkg.tar.gz is not the file that was rehearsed");
    });

    it("fails closed on a missing or empty rehearsed list", () => {
        const dir = folder({ a: "1" });
        expect(run(dir, "--expect", join(dir, "nothing.txt")).status).toBe(1);
        const empty = folder({ "list.txt": "" });
        const r = run(dir, "--expect", join(empty, "list.txt"));
        expect(r.status).toBe(1);
        expect(r.err).toContain("a was not rehearsed");
        expect(run().status).toBe(2);
    });
});
