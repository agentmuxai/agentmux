// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A chip dropped on another chip goes to the nearer of the two seams around it, not to the centre swap or the
// end-wedge split the generic zones give a thin pane. SPEC_CHIP_OVER_CHIP_DROP_2026_10_24.md. Where the ghost
// is drawn for the move is the drop preview's rect of the chip (futureLayout.test.ts, the trees with chips).

import { describe, expect, it } from "vitest";
import { chipOverChipDirection } from "../lib/chipPlaceholder";
import { findNode, newLayoutNode } from "../lib/layoutNode";
import { computeMoveNode } from "../lib/layoutTree";
import {
    DropDirection,
    FlexDirection,
    LayoutTreeActionType,
    type LayoutNode,
    type LayoutTreeMoveNodeAction,
} from "../lib/types";
import { newLayoutTreeState } from "./model";

// A leaf lays out against its parent, as balanceNode leaves a real tree.
const node = (id: string, minimized = false, dir = FlexDirection.Row) => {
    const n = newLayoutNode(dir, 10, undefined, { blockId: id });
    n.id = id;
    if (minimized) n.minimized = true;
    return n;
};
const branch = (id: string, dir: FlexDirection, children: LayoutNode[]) => {
    const n = newLayoutNode(dir, 10, children);
    n.id = id;
    return n;
};

describe("a chip dropped on another chip", () => {
    // A column strip m1 m2 m3 (36 px each, x 100..700) beside an expanded pane, and a chip d to drag.
    const build = (dir: FlexDirection) => {
        const leaf = dir === FlexDirection.Column ? FlexDirection.Row : FlexDirection.Column;
        const strip = branch("strip", dir, [node("m1", true, leaf), node("m2", true, leaf), node("m3", true, leaf)]);
        const root = branch("r", dir === FlexDirection.Column ? FlexDirection.Row : FlexDirection.Column, [
            node("a"),
            strip,
            node("d", true),
        ]);
        return { root, strip };
    };
    const colRect = (i: number): Dimensions => ({ top: 100 + i * 36, left: 100, width: 600, height: 36 });
    const rowRect = (i: number): Dimensions => ({ top: 100, left: 100 + i * 200, width: 200, height: 36 });

    /** What the drop is, as the model computes it: the direction, then the move. */
    const drop = (dir: FlexDirection, targetId: string, at: { x: number; y: number }) => {
        const { root, strip } = build(dir);
        const rects = dir === FlexDirection.Column ? colRect : rowRect;
        const idx = strip.children!.findIndex((c) => c.id === targetId);
        const direction = chipOverChipDirection(root, targetId, "d", rects(idx), at);
        if (direction === undefined) return { direction };
        const move = computeMoveNode(newLayoutTreeState(root), {
            type: LayoutTreeActionType.ComputeMove,
            nodeId: targetId,
            nodeToMoveId: "d",
            direction,
        }) as LayoutTreeMoveNodeAction;
        return { direction, move };
    };

    it("in a column, the upper half of the middle chip is the seam above it, wherever the cursor is", () => {
        // The centre of the chip (generic: a swap), its ends (generic: a split of the chip) and its middle third.
        for (const x of [101, 250, 400, 650, 699]) {
            const r = drop(FlexDirection.Column, "m2", { x, y: 140 });
            expect(r.direction, `x=${x}`).toBe(DropDirection.Top);
            expect(r.move).toMatchObject({ parentId: "strip", index: 1 });
        }
    });

    it("in a column, the lower half is the seam below the chip", () => {
        for (const x of [101, 400, 699]) {
            const r = drop(FlexDirection.Column, "m2", { x, y: 160 });
            expect(r.direction, `x=${x}`).toBe(DropDirection.Bottom);
            expect(r.move).toMatchObject({ parentId: "strip", index: 2 });
        }
    });

    it("at the strip's ends it is the strip's first and last place", () => {
        expect(drop(FlexDirection.Column, "m1", { x: 400, y: 110 }).move).toMatchObject({ parentId: "strip", index: 0 });
        expect(drop(FlexDirection.Column, "m3", { x: 400, y: 200 }).move).toMatchObject({ parentId: "strip", index: 3 });
    });

    it("in a row, the nearer vertical seam is chosen by the horizontal half", () => {
        const left = drop(FlexDirection.Row, "m2", { x: 320, y: 118 });
        expect(left.direction).toBe(DropDirection.Left);
        expect(left.move).toMatchObject({ parentId: "strip", index: 1 });
        const right = drop(FlexDirection.Row, "m2", { x: 450, y: 118 });
        expect(right.direction).toBe(DropDirection.Right);
        expect(right.move).toMatchObject({ parentId: "strip", index: 2 });
    });

    it("applies only chip over chip, inside the chip, in this tree", () => {
        const { root } = build(FlexDirection.Column);
        const r = colRect(1);
        expect(chipOverChipDirection(root, "a", "d", r, { x: 400, y: 140 }), "target not a chip").toBeUndefined();
        expect(chipOverChipDirection(root, "m2", "a", r, { x: 400, y: 140 }), "dragged not a chip").toBeUndefined();
        expect(chipOverChipDirection(root, "m2", "d", r, { x: 400, y: 10 }), "outside the chip").toBeUndefined();
        expect(
            chipOverChipDirection(root, "m2", "elsewhere", r, { x: 400, y: 140 }),
            "dragged from another tab"
        ).toBeUndefined();
    });
});

// In a Row with an expanded sibling the chips stack vertically over it (the slip geometry), so the
// nearer seam is chosen by the vertical half.
describe("a chip dropped on a chip stacked over an expanded pane in a Row", () => {
    const chips = (ids: string[]) => ids.map((id) => node(id, true, FlexDirection.Column));
    // The stack, 36 px each over an expanded pane, x 100..600; the chips stack in row order.
    const rectsFor =
        (stack: string[]) =>
        (n: LayoutNode): Dimensions => {
            const i = stack.indexOf(n.id);
            return i === -1
                ? { top: 100 + stack.length * 36, left: 100, width: 500, height: 300 }
                : { top: 100 + i * 36, left: 100, width: 500, height: 36 };
        };
    const drop = (row: LayoutNode[], stack: string[], targetId: string, at: { x: number; y: number }) => {
        const root = branch("r", FlexDirection.Row, row);
        const direction = chipOverChipDirection(root, targetId, "d", rectsFor(stack)(findNode(root, targetId)!), at);
        const move = computeMoveNode(newLayoutTreeState(root), {
            type: LayoutTreeActionType.ComputeMove,
            nodeId: targetId,
            nodeToMoveId: "d",
            direction: direction!,
        }) as LayoutTreeMoveNodeAction;
        return { direction, move };
    };
    const row = () => [...chips(["m1", "m2", "m3"]), node("e", false, FlexDirection.Column), ...chips(["d"])];

    it("the upper half of the middle chip is the seam above it, the lower half the seam below, at one x", () => {
        const stack = ["m1", "m2", "m3", "d"];
        const up = drop(row(), stack, "m2", { x: 300, y: 140 });
        expect(up.direction).toBe(DropDirection.Left);
        expect(up.move).toMatchObject({ parentId: "r", index: 1 });
        const down = drop(row(), stack, "m2", { x: 300, y: 160 });
        expect(down.direction).toBe(DropDirection.Right);
        expect(down.move).toMatchObject({ parentId: "r", index: 2 });
    });

    it("at the top of the stack it is the row's first place", () => {
        expect(drop(row(), ["m1", "m2", "m3", "d"], "m1", { x: 300, y: 110 }).move).toMatchObject({ parentId: "r", index: 0 });
    });

    it("when the pane before the seam is expanded, the chip still goes to its place in the stack below it", () => {
        // [A, m1, m2, B, d]: m1 and m2 stack over B. The seam before m1 has the expanded A before it.
        const rowA = () => [
            node("a", false, FlexDirection.Column),
            ...chips(["m1", "m2"]),
            node("b", false, FlexDirection.Column),
            ...chips(["d"]),
        ];
        const stack = ["m1", "m2", "d"];
        expect(drop(rowA(), stack, "m1", { x: 300, y: 110 }).move).toMatchObject({ parentId: "r", index: 1 });
        expect(drop(rowA(), stack, "m1", { x: 300, y: 125 }).move).toMatchObject({ parentId: "r", index: 2 });
        expect(drop(rowA(), stack, "m2", { x: 300, y: 160 }).move).toMatchObject({ parentId: "r", index: 3 });
    });
});
