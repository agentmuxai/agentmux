// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { listRows, pathOfId } from "./file-tree-list-rows";
import type { TreeRow } from "./tree-keyboard";

const row = (path: string, depth: number, isDir = true, expanded = false): TreeRow => ({
    path,
    name: path.slice(path.lastIndexOf("/") + 1) || "/",
    isDir,
    isSymlink: false,
    depth,
    parent: null,
    expanded,
});

describe("listRows", () => {
    it("names a row by its path, and gives a file no expanded state", () => {
        const rows = listRows([row("/home/a", 0, true, true), row("/home/a/x.ts", 1, false)]);
        expect(rows.map((r) => r.id)).toEqual(["/home/a", "/home/a/x.ts"]);
        expect(rows.map((r) => r.expanded)).toEqual([true, undefined]);
    });

    it("keeps both occurrences of a path shown twice, each with its own id and the path in its attribute", () => {
        // `/` opened down to HOME: /home/a is a root and is also inside `/`.
        const rows = listRows([row("/home/a", 0), row("/home/a/src", 1), row("/", 0), row("/home", 1), row("/home/a", 2), row("/home/a/src", 3)]);
        const ids = rows.map((r) => r.id);
        expect(new Set(ids).size).toBe(ids.length);
        expect(ids[0]).toBe("/home/a");
        expect(rows.map((r) => r.attr)).toEqual(["/home/a", "/home/a/src", "/", "/home", "/home/a", "/home/a/src"]);
        expect(rows.map((r) => r.depth)).toEqual([0, 1, 0, 1, 2, 3]);
        expect(rows.map((r) => pathOfId(r.id))).toEqual(rows.map((r) => r.data.path));
    });
});
