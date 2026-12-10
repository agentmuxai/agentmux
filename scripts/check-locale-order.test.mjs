// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The locale key-order check (wish#29): the first out-of-order key in a file, a nested object's own order, the
 * report form that CI runs today (exit 0, so main is not red before the one-time re-sort), the --check form that
 * fails on it, and --fix that rewrites the file in the one order.
 */

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";

import { compareKeys, DEFAULT_FILE, firstOutOfOrder, main, outOfOrder, sorted } from "./check-locale-order.mjs";

let dir;
afterEach(() => {
    if (dir) rmSync(dir, { recursive: true, force: true });
    dir = undefined;
});

function tempFile(name, body) {
    dir = dir ?? mkdtempSync(join(tmpdir(), "locale-order-"));
    const file = join(dir, name);
    writeFileSync(file, body);
    return file;
}

describe("check-locale-order", () => {
    it("orders keys case-sensitively by code unit, not by locale", () => {
        expect(compareKeys("A", "a")).toBeLessThan(0);
        expect(compareKeys("a.b", "a.c")).toBeLessThan(0);
        expect(["b", "A", "a", "B"].sort(compareKeys)).toEqual(["A", "B", "a", "b"]);
    });

    it("names the first key that sorts before the one above it", () => {
        expect(firstOutOfOrder(["a", "b", "c"])).toBeNull();
        expect(firstOutOfOrder(["a", "c", "b"])).toEqual({ at: 2, key: "b", previous: "c" });
        expect(firstOutOfOrder([])).toBeNull();
    });

    it("finds an out-of-order object at any depth", () => {
        expect(outOfOrder({ a: 1, b: { y: 1, x: 2 } })).toEqual([{ path: "b", at: 1, key: "x", previous: "y" }]);
        expect(outOfOrder({ b: 1, a: 2 })).toEqual([{ path: "", at: 1, key: "a", previous: "b" }]);
        // Array order is content, not keys: it is neither reordered nor reported.
        expect(outOfOrder({ a: [3, 2, 1] })).toEqual([]);
    });

    it("sorts nested keys and keeps array order", () => {
        expect(sorted({ b: { d: 1, c: 2 }, a: [2, 1] })).toEqual({ a: [2, 1], b: { c: 2, d: 1 } });
    });

    it("reports an ordered file as clean, in both forms", () => {
        const file = tempFile("sorted.json", '{"a": "1", "b": "2"}\n');
        expect(main([file])).toBe(0);
        expect(main([file, "--check"])).toBe(0);
    });

    it("fails only under --check, naming the first out-of-order key", () => {
        const file = tempFile("unsorted.json", '{"b": "1", "a": "2"}\n');
        expect(main([file])).toBe(0);
        expect(main([file, "--check"])).toBe(1);
    });

    it("--fix rewrites the file in key order, and --check then passes", () => {
        const file = tempFile("fix.json", '{"b": 1, "a": {"d": 1, "c": 2}}\n');
        expect(main([file, "--fix"])).toBe(0);
        expect(readFileSync(file, "utf8")).toBe('{\n    "a": {\n        "c": 2,\n        "d": 1\n    },\n    "b": 1\n}\n');
        expect(main([file, "--check"])).toBe(0);
    });

    it("does not fail on today's en.json: the wired form is report-only until the re-sort", () => {
        expect(main([DEFAULT_FILE])).toBe(0);
    });
});
