// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { canDockToSide, dockFocusedToSide, dockToSide, keyboardResizeOperations } from "./layoutKeyboard";
import type { LayoutModel } from "./layoutModel";
import { FlexDirection, LayoutTreeActionType, NavigateDirection, type LayoutNode } from "./types";

function leaf(id: string, size = 1): LayoutNode {
    return { id, size, flexDirection: FlexDirection.Row, data: { blockId: id } };
}
function split(id: string, dir: FlexDirection, children: LayoutNode[], size = 1): LayoutNode {
    return { id, size, flexDirection: dir, children };
}

// [ A | [ B / C ] ]
const tree = split("root", FlexDirection.Row, [
    leaf("A"),
    split("right", FlexDirection.Column, [leaf("B"), leaf("C")]),
]);

describe("keyboardResizeOperations", () => {
    it("Right grows a pane that has a neighbour to its right", () => {
        expect(keyboardResizeOperations(tree, "A", NavigateDirection.Right, 0.1)).toEqual([
            { nodeId: "A", size: 1.2 },
            { nodeId: "right", size: 0.8 },
        ]);
    });

    it("Right on the rightmost pane moves its left border, shrinking it", () => {
        const ops = keyboardResizeOperations(tree, "B", NavigateDirection.Right, 0.1);
        expect(ops).toEqual([
            { nodeId: "A", size: 1.2 },
            { nodeId: "right", size: 0.8 },
        ]);
    });

    it("Down/Up use the nearest column split", () => {
        expect(keyboardResizeOperations(tree, "B", NavigateDirection.Down, 0.1)).toEqual([
            { nodeId: "B", size: 1.2 },
            { nodeId: "C", size: 0.8 },
        ]);
        expect(keyboardResizeOperations(tree, "C", NavigateDirection.Up, 0.1)).toEqual([
            { nodeId: "B", size: 0.8 },
            { nodeId: "C", size: 1.2 },
        ]);
    });

    it("returns null when there is no split on that axis", () => {
        expect(keyboardResizeOperations(tree, "A", NavigateDirection.Down)).toBeNull();
    });

    it("stops at the minimum share instead of collapsing a pane", () => {
        const lopsided = split("root", FlexDirection.Row, [leaf("A", 1.85), leaf("B", 0.15)]);
        expect(keyboardResizeOperations(lopsided, "A", NavigateDirection.Right, 0.1)).toEqual([]);
    });
});

/** A layout model with just what docking reads: a tree and a reducer that records. */
function modelOf(root: LayoutNode, focusedNodeId?: string) {
    const treeReducer = vi.fn();
    return { model: { treeState: { rootNode: root }, focusedNodeId, treeReducer } as unknown as LayoutModel, treeReducer };
}

describe("docking a pane to a side", () => {
    it("moves a pane to the full-height edge by the move a drop on that dock makes", () => {
        const { model, treeReducer } = modelOf(tree);
        expect(dockToSide(model, "B", "left")).toBe(true);
        expect(treeReducer).toHaveBeenCalledWith({ type: LayoutTreeActionType.MoveToEdge, nodeId: "B", edge: "left" });
        expect(dockToSide(model, "A", "right")).toBe(true);
        expect(treeReducer).toHaveBeenLastCalledWith({ type: LayoutTreeActionType.MoveToEdge, nodeId: "A", edge: "right" });
    });

    it("offers no side the pane already is: the first column is the left dock, the last the right", () => {
        const { model, treeReducer } = modelOf(tree);
        expect(canDockToSide(model, "A", "left")).toBe(false);
        expect(canDockToSide(model, "A", "right")).toBe(true);
        expect(canDockToSide(model, "right", "right")).toBe(false);
        expect(dockToSide(model, "A", "left")).toBe(false);
        expect(treeReducer).not.toHaveBeenCalled();
    });

    it("offers nothing to a pane that stands alone, or a node the layout does not hold", () => {
        const { model } = modelOf(leaf("only"));
        expect(canDockToSide(model, "only", "left")).toBe(false);
        expect(canDockToSide(model, "only", "right")).toBe(false);
        expect(canDockToSide(modelOf(tree).model, "gone", "left")).toBe(false);
    });

    it("the keyboard entry docks the focused pane, and does nothing with none focused", () => {
        const focused = modelOf(tree, "C");
        expect(dockFocusedToSide(focused.model, "left")).toBe(true);
        expect(focused.treeReducer).toHaveBeenCalledWith({ type: LayoutTreeActionType.MoveToEdge, nodeId: "C", edge: "left" });
        const none = modelOf(tree);
        expect(dockFocusedToSide(none.model, "left")).toBe(false);
        expect(none.treeReducer).not.toHaveBeenCalled();
    });
});
