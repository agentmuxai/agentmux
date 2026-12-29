// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { FsEntry } from "@/types/rpc/FsEntry";
import {
    clickRow,
    EMPTY_SELECTION,
    folderAt,
    moveFocus,
    pruneSelection,
    selectAll,
    toggleFocused,
    topmost,
    type Selection,
} from "./files-selection";

function makeEntry(name: string, is_dir: boolean): FsEntry {
    return {
        name,
        is_dir,
        is_symlink: false,
        hidden: false,
        readonly: false,
        size: is_dir ? undefined : 100,
        mtime: 1000,
    };
}

describe("files-selection", () => {
    const order = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"];

    describe("EMPTY_SELECTION", () => {
        it("starts with empty names set and null focus and anchor", () => {
            expect(EMPTY_SELECTION.names.size).toBe(0);
            expect(EMPTY_SELECTION.focus).toBeNull();
            expect(EMPTY_SELECTION.anchor).toBeNull();
        });
    });

    describe("clickRow", () => {
        it("selects single row on plain click", () => {
            const sel = clickRow(EMPTY_SELECTION, order, "b.txt", { toggle: false, range: false });
            expect(sel.names).toEqual(new Set(["b.txt"]));
            expect(sel.focus).toBe("b.txt");
            expect(sel.anchor).toBe("b.txt");
        });

        it("toggles item in/out with toggle modifier", () => {
            const sel1 = clickRow(EMPTY_SELECTION, order, "b.txt", { toggle: true, range: false });
            expect(sel1.names).toEqual(new Set(["b.txt"]));

            const sel2 = clickRow(sel1, order, "d.txt", { toggle: true, range: false });
            expect(sel2.names).toEqual(new Set(["b.txt", "d.txt"]));

            const sel3 = clickRow(sel2, order, "b.txt", { toggle: true, range: false });
            expect(sel3.names).toEqual(new Set(["d.txt"]));
            expect(sel3.focus).toBe("b.txt");
            expect(sel3.anchor).toBe("b.txt");
        });

        it("selects forward and backward ranges when anchor is set", () => {
            const initial: Selection = { names: new Set(["b.txt"]), focus: "b.txt", anchor: "b.txt" };

            // Forward range b.txt -> d.txt
            const fwd = clickRow(initial, order, "d.txt", { toggle: false, range: true });
            expect(fwd.names).toEqual(new Set(["b.txt", "c.txt", "d.txt"]));
            expect(fwd.focus).toBe("d.txt");
            expect(fwd.anchor).toBe("b.txt");

            // Backward range b.txt -> a.txt
            const bwd = clickRow(initial, order, "a.txt", { toggle: false, range: true });
            expect(bwd.names).toEqual(new Set(["a.txt", "b.txt"]));
            expect(bwd.focus).toBe("a.txt");
            expect(bwd.anchor).toBe("b.txt");
        });

        it("selects a range starting from the first row", () => {
            const initial: Selection = { names: new Set(["a.txt"]), focus: "a.txt", anchor: "a.txt" };
            const sel = clickRow(initial, order, "c.txt", { toggle: false, range: true });
            expect(sel.names).toEqual(new Set(["a.txt", "b.txt", "c.txt"]));
            expect(sel.focus).toBe("c.txt");
            expect(sel.anchor).toBe("a.txt");
        });

        it("unions range with existing selection when toggle is also true", () => {
            const initial: Selection = { names: new Set(["a.txt"]), focus: "c.txt", anchor: "c.txt" };
            const sel = clickRow(initial, order, "e.txt", { toggle: true, range: true });
            expect(sel.names).toEqual(new Set(["a.txt", "c.txt", "d.txt", "e.txt"]));
            expect(sel.focus).toBe("e.txt");
            expect(sel.anchor).toBe("c.txt");
        });

        it("falls back to plain click when range is requested but anchor is null", () => {
            const sel = clickRow(EMPTY_SELECTION, order, "c.txt", { toggle: false, range: true });
            expect(sel.names).toEqual(new Set(["c.txt"]));
            expect(sel.focus).toBe("c.txt");
            expect(sel.anchor).toBe("c.txt");
        });

        it("falls back to target row when anchor is not in order", () => {
            const initial: Selection = { names: new Set(["missing.txt"]), focus: "missing.txt", anchor: "missing.txt" };
            const sel = clickRow(initial, order, "c.txt", { toggle: false, range: true });
            expect(sel.names).toEqual(new Set(["c.txt"]));
        });
    });

    describe("moveFocus", () => {
        it("returns selection unchanged if order is empty", () => {
            const sel = moveFocus(EMPTY_SELECTION, [], { delta: 1 }, { extend: false, focusOnly: false });
            expect(sel).toBe(EMPTY_SELECTION);
        });

        it("moves to first row on positive delta when focus is null", () => {
            const sel = moveFocus(EMPTY_SELECTION, order, { delta: 1 }, { extend: false, focusOnly: false });
            expect(sel.focus).toBe("a.txt");
            expect(sel.names).toEqual(new Set(["a.txt"]));
        });

        it("moves to last row on negative delta when focus is null", () => {
            const sel = moveFocus(EMPTY_SELECTION, order, { delta: -1 }, { extend: false, focusOnly: false });
            expect(sel.focus).toBe("e.txt");
            expect(sel.names).toEqual(new Set(["e.txt"]));
        });

        it("handles focus on nothing with zero or negative delta", () => {
            const zero = moveFocus(EMPTY_SELECTION, order, { delta: 0 }, { extend: false, focusOnly: false });
            expect(zero.focus).toBe("e.txt");

            const neg = moveFocus(EMPTY_SELECTION, order, { delta: -2 }, { extend: false, focusOnly: false });
            expect(neg.focus).toBe("e.txt");
        });

        it("moves to absolute index with to option", () => {
            const sel = moveFocus(EMPTY_SELECTION, order, { to: 2 }, { extend: false, focusOnly: false });
            expect(sel.focus).toBe("c.txt");
            expect(sel.names).toEqual(new Set(["c.txt"]));
        });

        it("moves focus by positive delta from existing focus", () => {
            const start: Selection = { names: new Set(["b.txt"]), focus: "b.txt", anchor: "b.txt" };
            const sel = moveFocus(start, order, { delta: 1 }, { extend: false, focusOnly: false });
            expect(sel.focus).toBe("c.txt");
            expect(sel.names).toEqual(new Set(["c.txt"]));
        });

        it("clamps movements within list boundaries", () => {
            const start: Selection = { names: new Set(["a.txt"]), focus: "a.txt", anchor: "a.txt" };
            const top = moveFocus(start, order, { delta: -5 }, { extend: false, focusOnly: false });
            expect(top.focus).toBe("a.txt");

            const end = moveFocus(start, order, { delta: 10 }, { extend: false, focusOnly: false });
            expect(end.focus).toBe("e.txt");
        });

        it("moves only focus when focusOnly modifier is true", () => {
            const start: Selection = { names: new Set(["b.txt"]), focus: "b.txt", anchor: "b.txt" };
            const sel = moveFocus(start, order, { delta: 1 }, { extend: false, focusOnly: true });
            expect(sel.focus).toBe("c.txt");
            expect(sel.names).toEqual(new Set(["b.txt"]));
            expect(sel.anchor).toBe("b.txt");
        });

        it("extends selection from anchor when extend modifier is true", () => {
            const start: Selection = { names: new Set(["b.txt"]), focus: "b.txt", anchor: "b.txt" };
            const sel = moveFocus(start, order, { delta: 2 }, { extend: true, focusOnly: false });
            expect(sel.focus).toBe("d.txt");
            expect(sel.names).toEqual(new Set(["b.txt", "c.txt", "d.txt"]));
            expect(sel.anchor).toBe("b.txt");
        });

        it("extends selection using focus as anchor when anchor is null", () => {
            const initial: Selection = { names: new Set(["b.txt"]), focus: "b.txt", anchor: null };
            const sel = moveFocus(initial, order, { delta: 2 }, { extend: true, focusOnly: false });
            expect(sel.focus).toBe("d.txt");
            expect(sel.anchor).toBe("b.txt");
            expect(sel.names).toEqual(new Set(["b.txt", "c.txt", "d.txt"]));
        });
    });

    describe("toggleFocused", () => {
        it("returns selection unchanged if focus is null", () => {
            expect(toggleFocused(EMPTY_SELECTION)).toBe(EMPTY_SELECTION);
        });

        it("removes focused row if already in selection", () => {
            const sel: Selection = { names: new Set(["a.txt", "b.txt"]), focus: "a.txt", anchor: "a.txt" };
            const next = toggleFocused(sel);
            expect(next.names).toEqual(new Set(["b.txt"]));
            expect(next.anchor).toBe("a.txt");
        });

        it("adds focused row if not in selection", () => {
            const sel: Selection = { names: new Set(["b.txt"]), focus: "a.txt", anchor: "b.txt" };
            const next = toggleFocused(sel);
            expect(next.names).toEqual(new Set(["b.txt", "a.txt"]));
            expect(next.anchor).toBe("a.txt");
        });
    });

    describe("folderAt", () => {
        it("returns undefined for non-element targets", () => {
            const map = new Map<string, FsEntry>();
            expect(folderAt(null, map)).toBeUndefined();
            expect(folderAt({} as EventTarget, map)).toBeUndefined();
        });

        it("identifies folders when target is inside a row or tile with is_dir: true", () => {
            const dir = makeEntry("src", true);
            const file = makeEntry("package.json", false);
            const byName = new Map<string, FsEntry>([
                ["src", dir],
                ["package.json", file],
            ]);

            const container = document.createElement("div");
            container.className = "files-rows";
            const row = document.createElement("div");
            row.className = "files-row";
            row.dataset.name = "src";
            const child = document.createElement("span");
            row.appendChild(child);
            container.appendChild(row);

            expect(folderAt(child, byName)).toBe(dir);

            // Regular file row returns undefined
            row.dataset.name = "package.json";
            expect(folderAt(child, byName)).toBeUndefined();

            // Unknown dataset name returns undefined
            row.dataset.name = "unknown";
            expect(folderAt(child, byName)).toBeUndefined();

            // Element outside files-row or files-tile returns undefined
            const outside = document.createElement("div");
            expect(folderAt(outside, byName)).toBeUndefined();
        });
    });

    describe("topmost", () => {
        it("filters out files and subdirectories contained in selected parent folders", () => {
            const parent = makeEntry("src", true);
            const childFile = makeEntry("src/index.ts", false);
            const childSubdir = makeEntry("src/utils", true);
            const childDeep = makeEntry("src/utils/math.ts", false);
            const siblingFile = makeEntry("src_test.ts", false);
            const otherFolder = makeEntry("docs", true);

            const input = [parent, childFile, childSubdir, childDeep, siblingFile, otherFolder];
            const result = topmost(input);

            expect(result).toEqual([parent, siblingFile, otherFolder]);
        });

        it("returns all entries when no directories are present", () => {
            const f1 = makeEntry("a.txt", false);
            const f2 = makeEntry("b.txt", false);
            expect(topmost([f1, f2])).toEqual([f1, f2]);
        });

        it("returns empty array for empty input", () => {
            expect(topmost([])).toEqual([]);
        });
    });

    describe("selectAll", () => {
        it("selects all names in order and defaults focus and anchor to first row", () => {
            const sel = selectAll(EMPTY_SELECTION, order);
            expect(sel.names).toEqual(new Set(order));
            expect(sel.focus).toBe("a.txt");
            expect(sel.anchor).toBe("a.txt");
        });

        it("preserves existing focus and anchor when already set", () => {
            const existing: Selection = { names: new Set(["c.txt"]), focus: "c.txt", anchor: "c.txt" };
            const sel = selectAll(existing, order);
            expect(sel.names).toEqual(new Set(order));
            expect(sel.focus).toBe("c.txt");
            expect(sel.anchor).toBe("c.txt");
        });

        it("sets null focus and anchor when order is empty", () => {
            const sel = selectAll(EMPTY_SELECTION, []);
            expect(sel.names.size).toBe(0);
            expect(sel.focus).toBeNull();
            expect(sel.anchor).toBeNull();
        });
    });

    describe("pruneSelection", () => {
        it("drops unlisted names from selection", () => {
            const sel: Selection = { names: new Set(["a.txt", "b.txt", "c.txt"]), focus: "a.txt", anchor: "a.txt" };
            const pruned = pruneSelection(sel, order, ["a.txt", "c.txt"]);
            expect(pruned.names).toEqual(new Set(["a.txt", "c.txt"]));
            expect(pruned.focus).toBe("a.txt");
            expect(pruned.anchor).toBe("a.txt");
        });

        it("moves focus to nearest surviving element when focused item is removed", () => {
            // b.txt removed: after is c.txt (d=1), which exists
            const sel: Selection = { names: new Set(["b.txt"]), focus: "b.txt", anchor: "b.txt" };
            const pruned = pruneSelection(sel, order, ["a.txt", "c.txt", "d.txt"]);
            expect(pruned.focus).toBe("c.txt");
            expect(pruned.anchor).toBe("c.txt");
        });

        it("moves focus to before element if after does not exist", () => {
            // e.txt removed: after out of bounds, before is d.txt
            const sel: Selection = { names: new Set(["e.txt"]), focus: "e.txt", anchor: "e.txt" };
            const pruned = pruneSelection(sel, order, ["a.txt", "b.txt", "d.txt"]);
            expect(pruned.focus).toBe("d.txt");
        });

        it("prunes when the first row was focused and moves focus to next available row", () => {
            const sel: Selection = { names: new Set(["a.txt"]), focus: "a.txt", anchor: "a.txt" };
            const pruned = pruneSelection(sel, order, ["b.txt", "c.txt"]);
            expect(pruned.focus).toBe("b.txt");
            expect(pruned.anchor).toBe("b.txt");
        });

        it("prunes when the first row was focused and only the last row survived", () => {
            const sel: Selection = { names: new Set(["a.txt"]), focus: "a.txt", anchor: "a.txt" };
            const pruned = pruneSelection(sel, order, ["e.txt"]);
            expect(pruned.focus).toBe("e.txt");
            expect(pruned.anchor).toBe("e.txt");
        });

        it("prunes when the last row was focused and moves focus to previous available row", () => {
            const sel: Selection = { names: new Set(["e.txt"]), focus: "e.txt", anchor: "e.txt" };
            const pruned = pruneSelection(sel, order, ["c.txt", "d.txt"]);
            expect(pruned.focus).toBe("d.txt");
            expect(pruned.anchor).toBe("d.txt");
        });

        it("skips non-surviving rows when searching backward for focus", () => {
            const sel: Selection = { names: new Set(["c.txt"]), focus: "c.txt", anchor: "c.txt" };
            const pruned = pruneSelection(sel, ["a.txt", "b.txt", "c.txt"], ["a.txt"]);
            expect(pruned.focus).toBe("a.txt");
        });

        it("preserves surviving anchor even if focus moved to another row", () => {
            const sel: Selection = { names: new Set(["a.txt", "c.txt"]), focus: "c.txt", anchor: "a.txt" };
            const pruned = pruneSelection(sel, order, ["a.txt", "d.txt"]);
            expect(pruned.anchor).toBe("a.txt");
            expect(pruned.focus).toBe("d.txt");
        });

        it("prunes when selection has no anchor and preserves surviving focus", () => {
            const sel: Selection = { names: new Set(["b.txt"]), focus: "b.txt", anchor: null };
            const pruned = pruneSelection(sel, order, ["b.txt", "c.txt"]);
            expect(pruned.focus).toBe("b.txt");
            expect(pruned.anchor).toBe("b.txt");
        });

        it("prunes when selection has no anchor and focused item is removed", () => {
            const sel: Selection = { names: new Set(["b.txt"]), focus: "b.txt", anchor: null };
            const pruned = pruneSelection(sel, order, ["c.txt"]);
            expect(pruned.focus).toBe("c.txt");
            expect(pruned.anchor).toBe("c.txt");
        });

        it("does not select undefined when searching beyond list bounds", () => {
            const sel: Selection = { names: new Set(["a.txt"]), focus: "a.txt", anchor: "a.txt" };
            const pruned = pruneSelection(sel, ["a.txt", "b.txt"], []);
            expect(pruned.focus).toBeNull();
        });

        it("sets focus and anchor to null when all elements are removed", () => {
            const sel: Selection = { names: new Set(["a.txt"]), focus: "a.txt", anchor: "a.txt" };
            const pruned = pruneSelection(sel, order, []);
            expect(pruned.names.size).toBe(0);
            expect(pruned.focus).toBeNull();
            expect(pruned.anchor).toBeNull();
        });
    });
});
