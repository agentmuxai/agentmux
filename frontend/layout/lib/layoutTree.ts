// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { lazy } from "@/util/util";
import {
    addChildAt,
    addIntermediateNode,
    balanceNode,
    findInsertLocationFromIndexArr,
    findNextInsertLocation,
    findNode,
    findNodeByBlockId,
    findParent,
    removeChild,
} from "./layoutNode";
import {
    DefaultNodeSize,
    DropDirection,
    FlexDirection,
    LayoutTreeActionType,
    ResizeNodeOperation,
    LayoutTreeComputeMoveNodeAction,
    LayoutTreeDeleteNodeAction,
    LayoutTreeFocusNodeAction,
    LayoutTreeInsertNodeAction,
    LayoutTreeInsertNodeAtIndexAction,
    LayoutTreeMagnifyNodeToggleAction,
    LayoutTreeMinimizeNodeAction,
    LayoutTreeMoveNodeAction,
    LayoutTreeMoveToEdgeAction,
    LayoutTreeResizeNodeAction,
    LayoutTreeState,
    LayoutTreeSwapNodeAction,
    LayoutEdge,
    LayoutNode,
    MoveOperation,
} from "./types";

import { DEFAULT_MAX_CHILDREN, newLayoutNode } from "./layoutNode";
import { alreadyHeld } from "./layoutDuplicates";
import { dockedStackOf, moveStackIntoDockColumn } from "./layoutRestore";
import { countExpandedLeaves, isEffectivelyMinimized, isNodeLocked } from "./layoutMinimize";
import { LayoutTreeReplaceNodeAction, LayoutTreeSplitHorizontalAction, LayoutTreeSplitVerticalAction } from "./types";

/**
 * Computes an operation for inserting a new node into the tree in the given direction relative to the specified node.
 *
 * @param layoutState The state of the tree.
 * @param computeInsertAction The operation to compute.
 */
/**
 * Whether a move of `node` under `parent` is refused because of minimize. A minimized pane (a
 * chip) moves like any pane and stays a chip where it lands; a fully-minimized branch does not
 * move; and only a chip may go into a chip or a strip of chips, where an expanded pane would be
 * laid out inside a header strip. SPEC_DRAG_MINIMIZED_PANES_2026_10_20.md §3 B. srv applies the
 * same rule (`move_node`, crates/srv-core/src/backend/layout/intent.rs).
 */
export function moveIsLockedByMinimize(node: LayoutNode | undefined, parent: LayoutNode | undefined): boolean {
    if (!node) return false;
    if (node.children?.length) return isEffectivelyMinimized(node);
    return isEffectivelyMinimized(parent) && !isNodeLocked(node);
}

/** A fully-minimized branch (a strip of chips) can't be swapped; a chip can. */
function isMinimizedBranch(node: LayoutNode | undefined): boolean {
    return !!node?.children?.length && isEffectivelyMinimized(node);
}

export function computeMoveNode(layoutState: LayoutTreeState, computeInsertAction: LayoutTreeComputeMoveNodeAction) {
    const rootNode = layoutState.rootNode;
    const { nodeId, nodeToMoveId, direction } = computeInsertAction;
    if (!nodeId || !nodeToMoveId) {
        console.warn("either nodeId or nodeToMoveId not set", nodeId, nodeToMoveId);
        return;
    }
    if (direction === undefined) {
        console.warn("No direction provided for insertItemInDirection");
        return;
    }

    if (nodeId === nodeToMoveId) {
        console.warn("Cannot compute move node action since both nodes are equal");
        return;
    }

    let newMoveOperation: MoveOperation;
    const parent = lazy(() => findParent(rootNode, nodeId));
    const grandparent = lazy(() => findParent(rootNode, parent().id));
    const indexInParent = lazy(() => parent()?.children.findIndex((child) => nodeId === child.id));
    const indexInGrandparent = lazy(() => grandparent()?.children.findIndex((child) => parent().id === child.id));
    const nodeToMoveParent = lazy(() => findParent(rootNode, nodeToMoveId));
    const nodeToMoveIndexInParent = lazy(() =>
        nodeToMoveParent()?.children.findIndex((child) => nodeToMoveId === child.id)
    );
    const isRoot = rootNode.id === nodeId;

    // TODO: this should not be necessary. The drag layer is having trouble tracking changes to the LayoutNode fields, so I need to grab the node again here to get the latest data.
    const node = findNode(rootNode, nodeId);
    // A cross-tab drag's node lives in ANOTHER tab's tree — findNode fails
    // for it, so the action carries the node object directly (nodeToMove).
    // See LayoutTreeComputeMoveNodeAction.nodeToMove.
    const isForeignNode = computeInsertAction.nodeToMove != null && !findNode(rootNode, nodeToMoveId);
    const nodeToMove = isForeignNode ? computeInsertAction.nodeToMove : findNode(rootNode, nodeToMoveId);

    if (!node || !nodeToMove) {
        console.warn("node or nodeToMove not set", nodeId, nodeToMoveId);
        return;
    }

    // Center means "swap the two panes" — meaningless when the dragged pane
    // isn't in this tree. Bail so no pending action (ghost) is produced; the
    // drop handler falls back to a plain append for direction-less drops.
    if (isForeignNode && direction === DropDirection.Center) return;
    if (isWideDirection(direction)) return isForeignNode ? undefined : computeMoveToEdge(layoutState, nodeToMoveId, direction);

    switch (direction) {
        case DropDirection.OuterTop:
            if (node.flexDirection === FlexDirection.Column) {
                const grandparentNode = grandparent();
                if (grandparentNode) {
                    const index = indexInGrandparent();
                    newMoveOperation = {
                        parentId: grandparentNode.id,
                        node: nodeToMove,
                        index,
                    };
                    break;
                }
            }
        case DropDirection.Top:
            if (node.flexDirection === FlexDirection.Column) {
                newMoveOperation = { parentId: nodeId, index: 0, node: nodeToMove };
            } else {
                if (isRoot)
                    newMoveOperation = {
                        node: nodeToMove,
                        index: 0,
                        insertAtRoot: true,
                    };

                const parentNode = parent();
                if (parentNode)
                    newMoveOperation = {
                        parentId: parentNode.id,
                        index: indexInParent() ?? 0,
                        node: nodeToMove,
                    };
            }
            break;
        case DropDirection.OuterBottom:
            if (node.flexDirection === FlexDirection.Column) {
                const grandparentNode = grandparent();
                if (grandparentNode) {
                    const index = indexInGrandparent() + 1;
                    newMoveOperation = {
                        parentId: grandparentNode.id,
                        node: nodeToMove,
                        index,
                    };
                    break;
                }
            }
        case DropDirection.Bottom:
            if (node.flexDirection === FlexDirection.Column) {
                newMoveOperation = { parentId: nodeId, index: 1, node: nodeToMove };
            } else {
                if (isRoot)
                    newMoveOperation = {
                        node: nodeToMove,
                        index: 1,
                        insertAtRoot: true,
                    };

                const parentNode = parent();
                if (parentNode)
                    newMoveOperation = {
                        parentId: parentNode.id,
                        index: indexInParent() + 1,
                        node: nodeToMove,
                    };
            }
            break;
        case DropDirection.OuterLeft:
            if (node.flexDirection === FlexDirection.Row) {
                const grandparentNode = grandparent();
                if (grandparentNode) {
                    const index = indexInGrandparent();
                    newMoveOperation = {
                        parentId: grandparentNode.id,
                        node: nodeToMove,
                        index,
                    };
                    break;
                }
            }
        case DropDirection.Left:
            if (node.flexDirection === FlexDirection.Row) {
                newMoveOperation = { parentId: nodeId, index: 0, node: nodeToMove };
            } else {
                const parentNode = parent();
                if (parentNode)
                    newMoveOperation = {
                        parentId: parentNode.id,
                        index: indexInParent(),
                        node: nodeToMove,
                    };
            }
            break;
        case DropDirection.OuterRight:
            if (node.flexDirection === FlexDirection.Row) {
                const grandparentNode = grandparent();
                if (grandparentNode) {
                    const index = indexInGrandparent() + 1;
                    newMoveOperation = {
                        parentId: grandparentNode.id,
                        node: nodeToMove,
                        index,
                    };
                    break;
                }
            }
        case DropDirection.Right:
            if (node.flexDirection === FlexDirection.Row) {
                newMoveOperation = { parentId: nodeId, index: 1, node: nodeToMove };
            } else {
                const parentNode = parent();
                if (parentNode)
                    newMoveOperation = {
                        parentId: parentNode.id,
                        index: indexInParent() + 1,
                        node: nodeToMove,
                    };
            }
            break;
        case DropDirection.Center:
            if (isMinimizedBranch(node) || isMinimizedBranch(nodeToMove)) return;
            if (nodeId !== rootNode.id && nodeToMoveId !== rootNode.id) {
                const swapAction: LayoutTreeSwapNodeAction = {
                    type: LayoutTreeActionType.Swap,
                    node1Id: nodeId,
                    node2Id: nodeToMoveId,
                };
                return swapAction;
            } else {
                console.warn("cannot swap");
            }
            break;
        default:
            throw new Error(`Invalid direction: ${direction}`);
    }

    // No indicator for a drop the move would refuse. A pane from another tab is placed by srv's
    // redock, which splits the target pane and can't split a chip (it minimizes the pane after
    // placing it instead), so it is offered the targets an expanded pane gets.
    const movedAs = isForeignNode ? { ...nodeToMove, minimized: undefined } : nodeToMove;
    // No place to put it (a split beside a lone pane whose root still points the other way, say).
    if (!newMoveOperation) return;
    if (moveIsLockedByMinimize(movedAs, findNode(rootNode, newMoveOperation.parentId))) return;
    if (
        newMoveOperation.parentId !== nodeToMoveParent()?.id ||
        (newMoveOperation.index !== nodeToMoveIndexInParent() &&
            newMoveOperation.index !== nodeToMoveIndexInParent() + 1)
    )
        return {
            type: LayoutTreeActionType.Move,
            ...newMoveOperation,
        } as LayoutTreeMoveNodeAction;
}

/** The edge of the layout a wide drop puts its band (or full-height column) at; none for a direction that is not one. */
export function edgeOfWideDirection(d: DropDirection | undefined): LayoutEdge | undefined {
    switch (d) {
        case DropDirection.WideTop:
            return "top";
        case DropDirection.WideCenter:
            return "middle";
        case DropDirection.WideBottom:
            return "bottom";
        case DropDirection.WideLeft:
            return "left";
        case DropDirection.WideRight:
            return "right";
        default:
            return undefined;
    }
}

/** A band or a full-height column across the whole layout (a pane of this tree only), wherever the pointer is on the layout. */
const isWideDirection = (d: DropDirection): boolean => edgeOfWideDirection(d) !== undefined;

/** The move of `nodeToMoveId` to be a band (or full-height column) across the layout, or none where it already is that or cannot be one. */
function computeMoveToEdge(layoutState: LayoutTreeState, nodeToMoveId: string, direction: DropDirection): LayoutTreeMoveToEdgeAction | undefined {
    const root = layoutState.rootNode;
    const edge = edgeOfWideDirection(direction);
    const moving = root && findNode(root, nodeToMoveId);
    if (!edge || !root || !moving || root.id === nodeToMoveId) return;
    if (moving.children?.length && isEffectivelyMinimized(moving)) return;
    // Already the first or the last row of a root column (or column of a root row): that band, where it is.
    const along = edge === "left" || edge === "right" ? FlexDirection.Row : FlexDirection.Column;
    if (edge !== "middle" && root.flexDirection === along && root.children) {
        const at = root.children.findIndex((child) => child.id === nodeToMoveId);
        if (at === (edge === "top" || edge === "left" ? 0 : root.children.length - 1)) return;
    }
    return { type: LayoutTreeActionType.MoveToEdge, nodeId: nodeToMoveId, edge };
}

/** The move that docks `nodeId` as the full-height left or right column of the layout (what dropping it on that dock does), or none where it already is that or cannot be. */
export function computeDockToSide(layoutState: LayoutTreeState, nodeId: string, side: "left" | "right"): LayoutTreeMoveToEdgeAction | undefined {
    return computeMoveToEdge(layoutState, nodeId, side === "left" ? DropDirection.WideLeft : DropDirection.WideRight);
}

export function moveNode(layoutState: LayoutTreeState, action: LayoutTreeMoveNodeAction) {
    const rootNode = layoutState.rootNode;
    if (!action) {
        console.error("no move node action provided");
        return;
    }
    if (action.parentId && action.insertAtRoot) {
        console.error("parent and insertAtRoot cannot both be defined in a move node action");
        return;
    }

    const node = findNode(rootNode, action.node.id) ?? action.node;
    const parent = findNode(rootNode, action.parentId);
    const oldParent = findParent(rootNode, action.node.id);

    if (moveIsLockedByMinimize(node, parent)) {
        console.warn("moveNode rejected: a strip of chips can't move, and only a chip may go into one");
        return;
    }

    let startingIndex = 0;

    // If moving under the same parent, we need to make sure that we are removing the child from its old position, not its new one.
    // If the new index is before the old index, we need to start our search for the node to delete after the new index position.
    // If a node is being moved under the same parent, it can keep its size. Otherwise, it should get reset.
    if (oldParent && parent) {
        if (oldParent.id === parent.id) {
            const curIndexInParent = parent.children!.indexOf(node);
            if (curIndexInParent >= action.index) {
                startingIndex = action.index + 1;
            }
        } else {
            node.size = DefaultNodeSize;
        }
    }

    if (!parent && action.insertAtRoot) {
        if (!rootNode.children) {
            addIntermediateNode(rootNode);
        }
        addChildAt(rootNode, action.index, node);
    } else if (parent) {
        addChildAt(parent, action.index, node);
    } else {
        throw new Error("Invalid InsertOperation");
    }

    // Remove nodeToInsert from its old parent
    if (oldParent) {
        removeChild(oldParent, node, startingIndex);
    }
    
}

/** Flex size of a band, and of the rest of the layout beside a band that wraps it (a third of the layout). */
const BAND_SIZE = DefaultNodeSize;
const BESIDE_BAND_SIZE = 2 * DefaultNodeSize;
/** The flex size of a band that takes `size` (a fraction, between a tenth and a half) of the layout beside the children of
 *  `rest`; the default third without one. Rounded to hundredths, as srv does (`band_beside`, intent.rs). */
function bandBeside(rest: LayoutNode, size?: number): number {
    if (size == null) return BAND_SIZE;
    const share = Math.min(0.5, Math.max(0.1, size));
    const others = rest.children.reduce((sum, c) => sum + c.size, 0);
    return Math.round(((others * share) / (1 - share)) * 100) / 100;
}
/** The flex sizes of a band and of the rest wrapped beside it, the band taking `size` of the two. */
function bandAndRest(size?: number): [number, number] {
    if (size == null) return [BAND_SIZE, BESIDE_BAND_SIZE];
    const share = Math.min(0.5, Math.max(0.1, size));
    const whole = 3 * DefaultNodeSize;
    return [Math.round(whole * share * 100) / 100, Math.round(whole * (1 - share) * 100) / 100];
}
/** Flex size of each half of the rest of the layout, above and below a band across the middle. */
const HALF_SIZE = 1.5 * DefaultNodeSize;

/**
 * Move a pane to be a band across the whole layout: take it out, then put it back as the full width of the layout at
 * its top, its bottom or its middle. The rest is balanced first, and what the band goes into depends on how it is
 * arranged:
 * - a column of rows: the band is one more row, first, last, or in the middle;
 * - one row of columns, or one pane: the band is above (or below) the rest, which becomes the rest of a new column;
 * - across the middle of a row of columns: its first half above the band, the others below it.
 * Nothing changes where the rest is one pane and the band is asked for the middle. The pane's own place closes.
 * A column down the left or right side is the same turned: one more column of a row of columns, first or last; else the
 * rest (a column of rows, or one pane) is wrapped in a new row beside it.
 * The middle of a column is after half of its rows, rounded up.
 * srv applies the same (`move_to_edge`, crates/srv-core/src/backend/layout/intent.rs).
 */
export function moveToEdge(layoutState: LayoutTreeState, action: LayoutTreeMoveToEdgeAction) {
    const { nodeId, edge } = action;
    const root = layoutState.rootNode;
    // A refusal throws, as the reducer does where srv refuses (layoutIntentActions.ts): the layout stays as it was.
    if (!root || root.id === nodeId) throw new Error(`moveToEdge: no pane to move, or it is the root: ${nodeId}`);
    const found = findNode(root, nodeId);
    if (!found || (found.children?.length && isEffectivelyMinimized(found))) {
        throw new Error(`moveToEdge rejected: no such pane, or a strip of chips: ${nodeId}`);
    }
    // Worked on a copy: a refusal below leaves the layout as it was.
    const node: LayoutNode = JSON.parse(JSON.stringify(found));
    let rest: LayoutNode = JSON.parse(JSON.stringify(root));
    const parent = findParent(rest, nodeId);
    const removed = findNode(rest, nodeId);
    if (!parent || !removed) throw new Error(`moveToEdge: ${nodeId} has no place in the layout`);
    const before = leafIds(rest);
    removeChild(parent, removed);
    restoreNearestIfAllMinimized(rest, before, leafIds(removed));
    rest = balanceNode(rest);
    // A row or column left holding one branch is that branch (the pane that left was its other child).
    while (rest.children?.length === 1 && rest.children[0].children?.length) rest = rest.children[0];
    node.size = BAND_SIZE;
    const inColumn = rest.flexDirection === FlexDirection.Column && !!rest.children?.length;
    const inRow = rest.flexDirection === FlexDirection.Row && !!rest.children?.length;
    let placed: LayoutNode;
    if ((edge === "left" || edge === "right") && inRow) {
        node.size = bandBeside(rest, action.size);
        addChildAt(rest, edge === "left" ? 0 : rest.children.length, node);
        placed = rest;
    } else if (edge === "left" || edge === "right") {
        [node.size, rest.size] = bandAndRest(action.size);
        placed = newLayoutNode(FlexDirection.Row, DefaultNodeSize, edge === "left" ? [node, rest] : [rest, node]);
    } else if (inColumn && edge !== "middle") {
        node.size = bandBeside(rest, action.size);
        addChildAt(rest, edge === "top" ? 0 : rest.children.length, node);
        placed = rest;
    } else if (inColumn) {
        addChildAt(rest, Math.ceil(rest.children.length / 2), node);
        placed = rest;
    } else if (edge !== "middle") {
        [node.size, rest.size] = bandAndRest(action.size);
        placed = newLayoutNode(FlexDirection.Column, DefaultNodeSize, edge === "top" ? [node, rest] : [rest, node]);
    } else if (rest.children?.length >= 2) {
        const half = Math.ceil(rest.children.length / 2);
        const above = newLayoutNode(FlexDirection.Row, HALF_SIZE, rest.children.slice(0, half));
        const below = newLayoutNode(FlexDirection.Row, HALF_SIZE, rest.children.slice(half));
        placed = newLayoutNode(FlexDirection.Column, DefaultNodeSize, [above, node, below]);
    } else {
        throw new Error("moveToEdge: one pane has no middle to put a band across");
    }
    layoutState.rootNode = placed;
}

export function insertNode(layoutState: LayoutTreeState, action: LayoutTreeInsertNodeAction) {
    if (!action?.node) {
        console.error("insertNode cannot run, no insert node action provided");
        return;
    }
    if (alreadyHeld(layoutState, action.node, action.focused)) return;
    if (!layoutState.rootNode) {
        layoutState.rootNode = action.node;
    } else {
        const insertLoc = findNextInsertLocation(layoutState.rootNode, DEFAULT_MAX_CHILDREN);
        // findNextInsertLocation skips minimize-locked candidates, so it finds
        // none only when every pane in the tab is minimized. The new pane then
        // goes in at the root, after the chips, and shows: a tab always shows
        // one pane (SPEC_DRAG_MINIMIZED_PANES_2026_10_20.md §3 C, item 8). srv
        // does the same (`insert_node`, backend/layout/intent.rs).
        if (!insertLoc?.node) {
            const root = layoutState.rootNode;
            addChildAt(root, Math.max(root.children?.length ?? 0, 1), action.node);
        } else if (isEffectivelyMinimized(insertLoc.node)) {
            console.warn("insertNode rejected: resolved location is minimize-locked", insertLoc.node.id);
            return;
        } else {
            addChildAt(insertLoc.node, insertLoc.index, action.node);
        }
        if (action.magnified) {
            layoutState.magnifiedNodeId = action.node.id;
            layoutState.focusedNodeId = action.node.id;
        }
    }
    if (action.focused) {
        layoutState.focusedNodeId = action.node.id;
    }
    
}

export function insertNodeAtIndex(layoutState: LayoutTreeState, action: LayoutTreeInsertNodeAtIndexAction) {
    if (!action?.node || !action?.indexArr) {
        console.error("insertNodeAtIndex cannot run, either node or indexArr field is missing");
        return;
    }
    if (alreadyHeld(layoutState, action.node, action.focused)) return;
    if (!layoutState.rootNode) {
        layoutState.rootNode = action.node;
    } else {
        const insertLoc = findInsertLocationFromIndexArr(layoutState.rootNode, action.indexArr);
        if (!insertLoc) {
            console.error("insertNodeAtIndex unable to find insert location");
            return;
        }
        // Minimized is a locked state: an explicit index path can still
        // resolve onto a locked node (unlike the heuristic locator, this one
        // follows a caller-supplied path rather than choosing among
        // candidates), so guard here — same rationale as insertNode above.
        if (isEffectivelyMinimized(insertLoc.node)) {
            console.warn("insertNodeAtIndex rejected: resolved location is minimize-locked", insertLoc.node.id);
            return;
        }
        addChildAt(insertLoc.node, insertLoc.index + 1, action.node);
        if (action.magnified) {
            layoutState.magnifiedNodeId = action.node.id;
            layoutState.focusedNodeId = action.node.id;
        }
    }
    if (action.focused) {
        layoutState.focusedNodeId = action.node.id;
    }
    
}

export function swapNode(layoutState: LayoutTreeState, action: LayoutTreeSwapNodeAction) {
    if (!action.node1Id || !action.node2Id) {
        console.error("invalid swapNode action, both node1 and node2 must be defined");
        return;
    }

    if (action.node1Id === layoutState.rootNode.id || action.node2Id === layoutState.rootNode.id) {
        console.error("invalid swapNode action, the root node cannot be swapped");
        return;
    }
    if (action.node1Id === action.node2Id) {
        console.error("invalid swapNode action, node1 and node2 are equal");
        return;
    }

    // A chip swaps like any pane and keeps its state; a strip of chips doesn't swap.
    if (
        isMinimizedBranch(findNode(layoutState.rootNode, action.node1Id)) ||
        isMinimizedBranch(findNode(layoutState.rootNode, action.node2Id))
    ) {
        console.warn("swapNode rejected: a swap endpoint is a strip of chips");
        return;
    }

    const parentNode1 = findParent(layoutState.rootNode, action.node1Id);
    const parentNode2 = findParent(layoutState.rootNode, action.node2Id);
    if (!parentNode1 || !parentNode2) {
        console.warn("swapNode rejected: a swap endpoint is gone");
        return;
    }
    const parentNode1Index = parentNode1.children!.findIndex((child) => child.id === action.node1Id);
    const parentNode2Index = parentNode2.children!.findIndex((child) => child.id === action.node2Id);

    const node1 = parentNode1.children![parentNode1Index];
    const node2 = parentNode2.children![parentNode2Index];

    const node1Size = node1.size;
    node1.size = node2.size;
    node2.size = node1Size;

    parentNode1.children[parentNode1Index] = node2;
    parentNode2.children[parentNode2Index] = node1;
    
}

export function deleteNode(layoutState: LayoutTreeState, action: LayoutTreeDeleteNodeAction) {
    if (!action?.nodeId) {
        console.error("no delete node action provided");
        return;
    }
    if (!layoutState.rootNode) {
        console.error("no root node");
        return;
    }
    if (layoutState.rootNode.id === action.nodeId) {
        layoutState.rootNode = undefined;
    } else {
        const parent = findParent(layoutState.rootNode, action.nodeId);
        if (parent) {
            const before = leafIds(layoutState.rootNode);
            const node = parent.children.find((child) => child.id === action.nodeId);
            const removed = leafIds(node);
            removeChild(parent, node);
            if (layoutState.focusedNodeId === node.id) {
                layoutState.focusedNodeId = undefined;
            }
            // A maximize that names a pane no longer in the tree would hide every pane left and draw none.
            if (layoutState.magnifiedNodeId && !findNode(layoutState.rootNode, layoutState.magnifiedNodeId)) {
                layoutState.magnifiedNodeId = undefined;
            }
            restoreNearestIfAllMinimized(layoutState.rootNode, before, removed);
        } else {
            console.error("unable to delete node, not found in tree");
        }
    }

    
}

/** The panes in reading order (depth first), to find "the nearest pane". */
function leafIds(node: LayoutNode | undefined, out: string[] = []): string[] {
    if (!node) return out;
    if (node.children?.length) node.children.forEach((c) => leafIds(c, out));
    else if (node.data !== undefined) out.push(node.id);
    return out;
}

/**
 * After a pane or a container left the tree (`removed`: its panes, in reading order): if every
 * pane left is minimized, restore the nearest one, the pane that followed it in reading order or
 * else the one before it, so a tab always shows one. `before` is the reading order with the
 * removed panes still in it. srv does the same (`restore_nearest_if_all_minimized`,
 * crates/srv-core/src/backend/layout/intent.rs).
 */
function restoreNearestIfAllMinimized(root: LayoutNode | undefined, before: string[], removed: string[]) {
    if (!root || countExpandedLeaves(root) > 0) return;
    const at = Math.max(0, before.indexOf(removed[0]));
    const order = [...before.slice(at).filter((id) => !removed.includes(id)), ...before.slice(0, at).reverse()];
    for (const id of order) {
        const node = findNode(root, id);
        if (node && !node.children?.length && node.data !== undefined) {
            node.minimized = undefined;
            return;
        }
    }
}

/**
 * Whether a resize must be refused whole: a target is gone, minimize-locked or given a size out of range. Resize ops
 * come in before/after pairs whose unit sum is conserved, so applying only some of them would leak flex units.
 */
export function resizeRefused(state: LayoutTreeState, action: { type: string; resizeOperations?: ResizeNodeOperation[] }): boolean {
    if (action.type !== LayoutTreeActionType.ResizeNode) return false;
    if (!action.resizeOperations) {
        console.error("invalid resizeNode operation. nodeSizes array must be defined.");
        return true;
    }
    for (const resize of action.resizeOperations) {
        if (!resize.nodeId || resize.size < 0 || resize.size > 100) {
            console.error("invalid resizeNode operation. nodeId must be defined and size must be between 0 and 100");
            return true;
        }
        const node = findNode(state.rootNode, resize.nodeId);
        // Gone: a pane that closed while its border was dragged. Minimized is a locked state.
        if (!node || isEffectivelyMinimized(node)) {
            console.warn(`resizeNode rejected: node ${resize.nodeId} is ${node ? "minimize-locked" : "gone"}`);
            return true;
        }
    }
    return false;
}

export function resizeNode(layoutState: LayoutTreeState, action: LayoutTreeResizeNodeAction) {
    if (resizeRefused(layoutState, action)) return;
    for (const resize of action.resizeOperations) {
        findNode(layoutState.rootNode, resize.nodeId)!.size = resize.size;
    }
}

export function focusNode(layoutState: LayoutTreeState, action: LayoutTreeFocusNodeAction) {
    if (!action.nodeId) {
        console.error("invalid focusNode operation, nodeId must be defined.");
        return;
    }

    layoutState.focusedNodeId = action.nodeId;
    
}

export function magnifyNodeToggle(layoutState: LayoutTreeState, action: LayoutTreeMagnifyNodeToggleAction) {
    if (!action.nodeId) {
        console.error("invalid magnifyNodeToggle operation. nodeId must be defined.");
        return;
    }
    if (layoutState.rootNode.id === action.nodeId) {
        console.warn(`cannot toggle magnification of node ${action.nodeId} because it is the root node.`);
        return;
    }
    if (layoutState.magnifiedNodeId === action.nodeId) {
        layoutState.magnifiedNodeId = undefined;
    } else {
        layoutState.magnifiedNodeId = action.nodeId;
        layoutState.focusedNodeId = action.nodeId;
    }
    
}

/**
 * Show a leaf as a header chip (`minimized`), ending its magnify (also for a
 * pane that already is a chip). Its size is kept: the chip's geometry is
 * derived at render. The last pane still showing content stays: the window
 * always keeps one.
 */
export function minimizeNode(layoutState: LayoutTreeState, action: LayoutTreeMinimizeNodeAction) {
    const node = findNode(layoutState.rootNode, action.nodeId);
    if (!node || node.children?.length) return;
    if (!node.minimized && countExpandedLeaves(layoutState.rootNode) <= 1) return;
    if (layoutState.magnifiedNodeId === action.nodeId) layoutState.magnifiedNodeId = undefined;
    node.minimized = true;
}

/** Show a minimized leaf again. */
export function restoreNode(layoutState: LayoutTreeState, action: LayoutTreeMinimizeNodeAction) {
    const node = findNode(layoutState.rootNode, action.nodeId);
    if (!node || node.children?.length) return;
    // A chip docked onto a pane of its Row grows in that pane's column, not in a column of its own.
    const stack = dockedStackOf(layoutState.rootNode, node);
    node.minimized = undefined;
    if (stack) moveStackIntoDockColumn(stack.row, stack.dock, stack.items);
}

export function clearTree(layoutState: LayoutTreeState) {
    layoutState.rootNode = undefined;
    layoutState.leafOrder = undefined;
    layoutState.focusedNodeId = undefined;
    layoutState.magnifiedNodeId = undefined;
    
}

export function replaceNode(layoutState: LayoutTreeState, action: LayoutTreeReplaceNodeAction) {
    const { targetNodeId, newNode } = action;
    if (layoutState.rootNode.id === targetNodeId) {
        newNode.size = layoutState.rootNode.size; // preserve size
        layoutState.rootNode = newNode;
    } else {
        const parent = findParent(layoutState.rootNode, targetNodeId);
        if (!parent) {
            console.error("replaceNode: Parent not found for", targetNodeId);
            return;
        }
        const index = parent.children.findIndex((child) => child.id === targetNodeId);
        if (index === -1) {
            console.error("replaceNode: Target node not found in parent's children", targetNodeId);
            return;
        }
        // Preserve the old node's size.
        const targetNode = parent.children[index];
        newNode.size = targetNode.size;
        parent.children[index] = newNode;
    }
    if (action.focused) {
        layoutState.focusedNodeId = newNode.id;
    }
    
}

// Carve newNode's size out of targetNode's CURRENT size, split proportionally
// by `sizeFraction` (e.g. 0.5 for a 50/50 inner-direction drop, 0.2 for an
// outer-direction drop's leaf/5 band). Returns the target's size as it was
// BEFORE this mutation, which the wrap branch needs (it re-parents the
// target's original footprint into a new group).
//
// The point of mutating targetNode.size (rather than just sizing newNode,
// as an earlier version of this fix did) is the splice branch: newNode joins
// the SAME children array as any other siblings there, and every sibling's
// rendered pixel size depends on the parent's total pool
// (`layoutGeometry.ts:updateTreeHelper`'s pixelToSizeRatio). Carving from the
// target keeps that pool constant, so unrelated siblings are pixel-for-pixel
// unaffected by the split — only the target's own slot divides into the
// ghost's two sub-rects. See ANALYSIS_FLOATING_PANE_GHOST_LANDING_DISCONNECT_2026_07_04.md.
function applySizeFraction(
    targetNode: LayoutNode,
    newNode: LayoutNode,
    sizeFraction: number | undefined,
    keepSize?: boolean
): number {
    const originalSize = targetNode.size;
    if (sizeFraction != null) {
        const fraction = Math.min(Math.max(sizeFraction, 0.05), 0.95);
        newNode.size = fraction * originalSize;
        targetNode.size = (1 - fraction) * originalSize;
    } else if (!keepSize) {
        // No fraction (an agent opening a pane beside another): the new pane weighs what the target does, so the two
        // share the slot equally. A fixed default weight against a target whose weight has drifted from it (the
        // weights of a tab that has been resized and split for a while are on no fixed scale) left the target a
        // sliver, under its floor (RCA_PANE_RESIZE_STUCK_IN_ONE_TAB_2026_12_07.md). srv does the same (`split`, intent.rs).
        newNode.size = originalSize;
    }
    return originalSize;
}

// ─── SPLIT HORIZONTAL ─────────────────────────────────────────────────────────────

export function splitHorizontal(layoutState: LayoutTreeState, action: LayoutTreeSplitHorizontalAction) {
    const { targetNodeId, newNode, position, sizeFraction, keepSize } = action;
    const targetNode = findNode(layoutState.rootNode, targetNodeId);
    if (!targetNode) {
        console.error("splitHorizontal: Target node not found", targetNodeId);
        return;
    }
    // Minimized is a locked state: splitting would spawn a full pane inside a header strip.
    if (isEffectivelyMinimized(targetNode)) {
        console.warn("splitHorizontal rejected: target is minimize-locked", targetNodeId);
        return;
    }
    const originalTargetSize = applySizeFraction(targetNode, newNode, sizeFraction, keepSize);

    const parent = findParent(layoutState.rootNode, targetNodeId);
    if (parent && parent.flexDirection === FlexDirection.Row) {
        const index = parent.children.findIndex((child) => child.id === targetNodeId);
        if (index === -1) {
            console.error("splitHorizontal: Target node not found in parent's children", targetNodeId);
            return;
        }
        const insertIndex = position === "before" ? index : index + 1;
        // Directly splice in the new node instead of calling addChildAt (which may flatten nodes)
        parent.children.splice(insertIndex, 0, newNode);
    } else {
        // Otherwise, if no parent or parent's flexDirection is not Row, we need to wrap
        // Create a new group node with horizontal layout.
        // IMPORTANT: pass an initial children array so the new node is valid.
        // Use the target's PRE-split size so the group inherits the exact
        // footprint the target used to occupy in the outer parent.
        const groupNode = newLayoutNode(FlexDirection.Row, originalTargetSize, [targetNode], undefined);
        // Now decide the ordering based on the "position"
        groupNode.children = position === "before" ? [newNode, targetNode] : [targetNode, newNode];
        if (parent) {
            const index = parent.children.findIndex((child) => child.id === targetNodeId);
            if (index === -1) {
                console.error("splitHorizontal (wrap): Target node not found in parent's children", targetNodeId);
                return;
            }
            parent.children[index] = groupNode;
        } else {
            layoutState.rootNode = groupNode;
        }
    }
    if (action.focused) {
        layoutState.focusedNodeId = newNode.id;
    }

}

// ─── SPLIT VERTICAL ─────────────────────────────────────────────────────────────

export function splitVertical(layoutState: LayoutTreeState, action: LayoutTreeSplitVerticalAction) {
    const { targetNodeId, newNode, position, sizeFraction, keepSize } = action;
    const targetNode = findNode(layoutState.rootNode, targetNodeId);
    if (!targetNode) {
        console.error("splitVertical: Target node not found", targetNodeId);
        return;
    }
    // Minimized is a locked state: splitting would spawn a full pane inside a header strip.
    if (isEffectivelyMinimized(targetNode)) {
        console.warn("splitVertical rejected: target is minimize-locked", targetNodeId);
        return;
    }
    const originalTargetSize = applySizeFraction(targetNode, newNode, sizeFraction, keepSize);

    const parent = findParent(layoutState.rootNode, targetNodeId);
    if (parent && parent.flexDirection === FlexDirection.Column) {
        const index = parent.children.findIndex((child) => child.id === targetNodeId);
        if (index === -1) {
            console.error("splitVertical: Target node not found in parent's children", targetNodeId);
            return;
        }
        const insertIndex = position === "before" ? index : index + 1;
        // For vertical splits in an already vertical parent, splice directly.
        parent.children.splice(insertIndex, 0, newNode);
    } else {
        // Wrap target node in a new vertical group.
        // Create group node with an initial children array so that validation passes.
        // Use the target's PRE-split size so the group inherits the exact
        // footprint the target used to occupy in the outer parent.
        const groupNode = newLayoutNode(FlexDirection.Column, originalTargetSize, [targetNode], undefined);
        groupNode.children = position === "before" ? [newNode, targetNode] : [targetNode, newNode];
        if (parent) {
            const index = parent.children.findIndex((child) => child.id === targetNodeId);
            if (index === -1) {
                console.error("splitVertical (wrap): Target node not found in parent's children", targetNodeId);
                return;
            }
            parent.children[index] = groupNode;
        } else {
            layoutState.rootNode = groupNode;
        }
    }
    if (action.focused) {
        layoutState.focusedNodeId = newNode.id;
    }

}
