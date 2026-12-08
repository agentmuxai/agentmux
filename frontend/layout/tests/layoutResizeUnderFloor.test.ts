// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A border beside a group that is already under its floor must still move (RCA_PANE_RESIZE_STUCK_IN_ONE_TAB_2026_12_07.md).
// A pane opened beside another with no fraction takes its target's weight, as srv's split does (intent.rs).

import { assert, test } from "vitest";
import { minExtentPx, MinNodeSizePx, sideStaysUsable } from "../lib/layoutResize";
import { splitHorizontal, splitVertical } from "../lib/layoutTree";
import { FlexDirection, LayoutTreeActionType, type LayoutNode } from "../lib/types";
import { newLayoutNode } from "../lib/layoutNode";
import { newLayoutTreeState } from "./model";

const noBrowser = () => false;

function leaf(id: string, size: number): LayoutNode {
    return { id, data: { blockId: id }, flexDirection: FlexDirection.Row, size };
}

test("a side under its floor may grow or stay, and may not shrink; a side over it keeps the floor", () => {
    // Under its floor (100 against 128), started at 100: no smaller, any larger.
    assert.isTrue(sideStaysUsable(100, 128, 100));
    assert.isTrue(sideStaysUsable(120, 128, 100));
    assert.isTrue(sideStaysUsable(300, 128, 100));
    assert.isFalse(sideStaysUsable(99, 128, 100));
    // Over its floor (400 against 128): it stops at the floor, as before.
    assert.isTrue(sideStaysUsable(128, 128, 400));
    assert.isFalse(sideStaysUsable(127, 128, 400));
});

test("the column that holds a row whose pane is a sliver needs more than it was drawn", () => {
    // A column of 542 px holding a row of two panes weighing 2.826 and 10 (a new pane's old default): the sliver is
    // 22% of the row, so the row needs 128 / 0.22 = 581 px, and the whole column with it.
    const row: LayoutNode = {
        id: "row",
        flexDirection: FlexDirection.Row,
        size: 2.826,
        children: [leaf("korp", 2.826), leaf("new", 10)],
    };
    const column: LayoutNode = { id: "col", flexDirection: FlexDirection.Column, size: 6.98, children: [leaf("above", 2.442), row] };
    const need = minExtentPx(column, FlexDirection.Row, noBrowser);
    assert.isAbove(need, 542, "the drawn width is under the group's floor: the state the drag was stuck in");
    assert.closeTo(need, (MinNodeSizePx * (2.826 + 10)) / 2.826, 0.01);
});

test("a fraction still carves the target's slot, as before", () => {
    const target = newLayoutNode(undefined, 8, undefined, { blockId: "t" });
    const root = newLayoutNode(FlexDirection.Row, undefined, [target]);
    const state = newLayoutTreeState(root);
    const opened = newLayoutNode(undefined, 10, undefined, { blockId: "n" });
    splitHorizontal(state, { type: LayoutTreeActionType.SplitHorizontal, targetNodeId: target.id, newNode: opened, position: "after", sizeFraction: 0.25 });
    assert.deepEqual(
        state.rootNode.children!.map((c) => c.size),
        [6, 2]
    );
});

test("a pane opened beside another with no fraction takes the target's weight: wrap", () => {
    const target = newLayoutNode(undefined, 2.826, undefined, { blockId: "korp" });
    const above = newLayoutNode(undefined, 2.442, undefined, { blockId: "above" });
    const root = newLayoutNode(FlexDirection.Column, undefined, [above, target]);
    const state = newLayoutTreeState(root);
    const opened = newLayoutNode(undefined, 10, undefined, { blockId: "kest" });
    splitHorizontal(state, { type: LayoutTreeActionType.SplitHorizontal, targetNodeId: target.id, newNode: opened, position: "after" });
    const group = state.rootNode.children![1];
    assert.equal(group.flexDirection, FlexDirection.Row);
    assert.equal(group.size, 2.826, "the group keeps the footprint the target had");
    assert.equal(group.children![0].size, 2.826);
    assert.equal(group.children![1].size, 2.826, "the new pane shares the slot equally, not 10 against 2.826");
});

test("a pane opened beside another with no fraction takes the target's weight: splice", () => {
    const a = newLayoutNode(undefined, 3, undefined, { blockId: "a" });
    const b = newLayoutNode(undefined, 3, undefined, { blockId: "b" });
    const state = newLayoutTreeState(newLayoutNode(FlexDirection.Column, undefined, [a, b]));
    const opened = newLayoutNode(undefined, 10, undefined, { blockId: "c" });
    splitVertical(state, { type: LayoutTreeActionType.SplitVertical, targetNodeId: b.id, newNode: opened, position: "after" });
    assert.deepEqual(
        state.rootNode.children!.map((c) => c.size),
        [3, 3, 3]
    );
});

test("a size srv sent with the split is kept (keepSize)", () => {
    const target = newLayoutNode(undefined, 8, undefined, { blockId: "t" });
    const state = newLayoutTreeState(newLayoutNode(FlexDirection.Row, undefined, [target]));
    const opened = newLayoutNode(undefined, 3, undefined, { blockId: "n" });
    splitHorizontal(state, { type: LayoutTreeActionType.SplitHorizontal, targetNodeId: target.id, newNode: opened, position: "before", keepSize: true });
    assert.deepEqual(
        state.rootNode.children!.map((c) => c.size),
        [3, 8]
    );
});
