// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The split of the hovered pane that a drop on one of its sides makes, for a pane that is not in the tree (a
 * pane or a tab from another window tab, a floating pane, a tab pill leaving its pane).
 *
 * The splits are not written here: they are `drop-splits.json`, the list srv commits from
 * (`queue_target_layout_split` reads the same file through crates/srv-core `backend/layout/drop_split.rs`). What
 * the page shows for a drop, the direction it sends srv and what srv then does are one entry of that list, so
 * the three cannot differ. srv's tree for every entry is replayed by tests/dropSplits.test.ts.
 */

import list from "./drop-splits.json";
import { DropDirection, LayoutTreeActionType, type LayoutNode, type LayoutTreeAction } from "./types";

export type PlacementSide = "left" | "right" | "up" | "down";

/** One split srv commits: the direction that asks for it, and the split of the hovered pane it makes. */
export interface DropSplit {
    direction: DropDirection;
    /** The side of the hovered pane the new pane lands on. */
    side: PlacementSide;
    /** The drop beside the pane's whole group: srv makes it a narrow band of the pane, which the page never asks for. */
    outer: boolean;
    horizontal: boolean;
    position: "before" | "after";
    /** The share of the hovered pane the new pane takes. */
    sizeFraction: number;
}

const SPLITS = list.splits as DropSplit[];

/** The split srv commits for `direction`; none where it has no split (the middle, a band, no direction). */
export function dropSplitOf(direction: DropDirection | undefined): DropSplit | undefined {
    return SPLITS.find((s) => s.direction === direction);
}

/** The split the page asks for on `side`: of srv's splits there, the one of the pane itself. */
export function dropSplitOfSide(side: PlacementSide | undefined): DropSplit | undefined {
    return SPLITS.find((s) => s.side === side && !s.outer);
}

/** The side of the hovered pane a direction puts the new pane on; undefined for the centre and for none. */
export function sideOfDirection(direction: DropDirection | undefined): PlacementSide | undefined {
    return dropSplitOf(direction)?.side;
}

/** The direction the page sends srv for a drop in `direction`: the one whose split it shows. */
export function sentDirection(direction: DropDirection | undefined): DropDirection | undefined {
    return dropSplitOfSide(sideOfDirection(direction))?.direction ?? direction;
}

/** `split` as the tree action that makes it: `newNode` beside `targetNodeId`. `focused` is left out unless given. */
export function splitActionOf(split: DropSplit, targetNodeId: string, newNode: LayoutNode | undefined, focused?: boolean): LayoutTreeAction {
    return {
        type: split.horizontal ? LayoutTreeActionType.SplitHorizontal : LayoutTreeActionType.SplitVertical,
        targetNodeId,
        newNode,
        position: split.position,
        sizeFraction: split.sizeFraction,
        ...(focused === undefined ? {} : { focused }),
    } as LayoutTreeAction;
}
