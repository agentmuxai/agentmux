// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { findNode, findNodeByBlockId } from "./layoutNode";
import { newLayoutNode } from "./layoutNode";
import {
    LayoutNode,
    LayoutNodeAdditionalProps,
    LayoutTreeActionType,
    LayoutTreeDeleteNodeAction,
    LayoutTreeInsertNodeAction,
    LayoutTreeMagnifyNodeToggleAction,
} from "./types";
import { effectiveStack, removeMemberFromStack } from "./stackMembers";
import { setTransform } from "./utils";
import type { LayoutModel } from "./layoutModel";
import { clearLeafRevealGate } from "@/app/store/tab-reveal";
import { blockHoverPanels } from "@/app/drag/drag-session";
import { sendViewIntent } from "./layoutIntents";
import { askBeforeClose, beginClosing, beginLeaving, endClosing, endLeaving } from "./layoutClosing";
import { afterFrame, closeTraceRing, type CloseTrace } from "./closeTrace";
import { controlFramePainted, controlPaintPassed, deferToAfterPaint } from "./controls/controlPath";
import { floaterLabelOfThisPage, hideThisFloater, showThisFloater } from "@/app/workspace/floater-hide";

/**
 * Toggle magnification of a given node.
 * @param model The LayoutModel instance.
 * @param nodeId The id of the node that is being magnified.
 * @param setState Whether to persist the state change.
 * @param focused Whether to request node focus once committed. false for a
 * programmatic un-magnify that must leave the user's focus where it is.
 */
export function magnifyNodeToggle(model: LayoutModel, nodeId: string, setState = true, focused = true) {
    // The pinned pane is not maximized, from any control: it is drawn at its own place in every tab.
    if (model.magnifiedNodeId !== nodeId && model.pinnedNodeId === nodeId) return;
    const action: LayoutTreeMagnifyNodeToggleAction = {
        type: LayoutTreeActionType.MagnifyNodeToggle,
        nodeId: nodeId,
        ...(focused ? {} : { focused: false }),
    };

    blockHoverPanels();
    // Unset the last ephemeral node id to ensure the magnify animation sits on top of the layout.
    model.lastEphemeralNodeId = undefined;

    model.treeReducer(action, setState);
}

/**
 * Remove a pane whose only tab was just moved into another pane
 * (`moveMemberAcrossStacks` returned "emptied"). This is a MOVE, not a
 * close, so it deliberately does not go through `closeNode` below:
 * `closeNode` asks `beforeNodeDelete` (the "something is still running"
 * prompt — nothing is being stopped here) and then calls `onNodeDelete`,
 * which deletes the block: the very block that was just moved, killing a
 * live agent session. That exact bug happened once for a different move
 * (incident R1 / #1681 — see layoutPersistence.ts's DeleteNode case).
 *
 * Only edits `model.treeState` (setState=false); the caller commits. Local
 * only: srv removes the pane with the move.
 * SPEC_PANE_TAB_DRAG_LANDING_FLASH_AND_LAST_TAB_CLOSE_2026_09_24.md §4.2.
 */
export function removeLeafEmptiedByMove(model: LayoutModel, nodeId: string): void {
    if (nodeId === model.magnifiedNodeId) {
        magnifyNodeToggle(model, nodeId, false);
    }
    const deleteAction: LayoutTreeDeleteNodeAction = {
        type: LayoutTreeActionType.DeleteNode,
        nodeId,
    };
    // srv removes the pane itself, with the move that emptied it.
    model.treeReducer(deleteAction, false, { local: true });
    clearLeafRevealGate(nodeId);
}

/**
 * Remove one block that has MOVED elsewhere (torn off into a floating pane,
 * redocked into another window) from the leaf holding it, stack-aware:
 * - one tab of a multi-tab pane: just that member leaves
 *   (`removeMemberFromStack`; its right-hand neighbour becomes visible if it
 *   was the visible one), and the pane and its other tabs stay;
 * - the pane's only tab: the pane goes, as a move (`removeLeafEmptiedByMove`,
 *   never `closeNode`, which would delete the block).
 * Only edits `model.treeState`; the caller commits.
 * SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §3.5 (design 3).
 */
export function removeBlockFromLeaf(model: LayoutModel, leaf: LayoutNode, blockId: string): void {
    if (leaf.data && removeMemberFromStack(leaf.data, blockId)) return;
    removeLeafEmptiedByMove(model, leaf.id);
}

/**
 * `removeBlockFromLeaf` for whichever leaf holds `blockId` (visible OR
 * background member), then commit. Returns false, touching nothing, when no
 * leaf holds it (e.g. the backend's queued `delete` for the same move got
 * here first) — so calling it for an already-removed block is a safe no-op.
 *
 * Replaces the tear-off paths' old `treeReducer(DeleteNode,
 * getNodeByBlockId(blockId).id)`, which deleted the WHOLE leaf even when the
 * block was one background tab of it, taking its sibling tabs along.
 */
export function removeMovedBlock(model: LayoutModel, blockId: string): boolean {
    const root = model.treeState.rootNode;
    const leaf = root && findNodeByBlockId(root, blockId);
    if (!leaf) return false;
    removeBlockFromLeaf(model, leaf, blockId);
    model.updateTree(false);
    model.setter(model.localTreeStateAtom, { ...model.treeState });
    // Nothing to send: srv takes the block out of this tab's layout as part
    // of the move (`queue_source_layout_delete`).
    return true;
}

/**
 * Close a given node and update the tree state.
 * @param model The LayoutModel instance.
 * @param nodeId The id of the node that is being closed.
 * @param opts.confirmed The caller already asked `model.beforeNodeDelete` for
 * this pane and the user said yes — skip asking again.
 */
export async function closeNode(model: LayoutModel, nodeId: string, opts?: { confirmed?: boolean; paintFirst?: boolean }) {
    // A pane is closed once at a time: a second click while the first is still asking (the
    // busy-agent check, a prompt) or closing would run the whole thing again, and the second
    // ClosePane for the same blocks is what reported a failure for a close that was working.
    let closing = closingNodes.get(model);
    if (!closing) closingNodes.set(model, (closing = new Set()));
    if (closing.has(nodeId)) return;
    closing.add(nodeId);
    blockHoverPanels();
    // The pane says it is closing from this frame on, before the close's first await
    // (SPEC_PANE_CLOSING_INDICATOR_AND_FASTER_CLOSE_2026_10_28.md §2).
    const leaf = findNode(model.treeState.rootNode, nodeId);
    const tabs = leaf?.data ? effectiveStack(leaf.data).length : 1;
    beginClosing(model, nodeId, tabs);
    const trace = closeTraceRing.start(`pane ${nodeId.slice(0, 4)} ${tabs} tab${tabs === 1 ? "" : "s"}`);
    // A control's close: the pane's own exit (a fade, on opacity alone) starts in the click's frame, before the guards
    // are asked (an agent pane's guard is a call to srv); the layout change that takes it out of the tree, and everything
    // after it, waits for that frame to be drawn (anything other than the animation can happen after it starts).
    const exit = opts?.paintFirst && nodeId !== model.magnifiedNodeId ? startExit(model, nodeId, trace) : undefined;
    try {
        await closeNodeOnce(model, nodeId, opts, trace, exit);
    } catch (err) {
        trace.end("failed");
        throw err;
    } finally {
        trace.end("kept");
        closing.delete(nodeId);
        // Gone, or kept: either way the pane is not closing any more.
        endClosing(model, nodeId);
        endLeaving(model, nodeId);
    }
}

/** The pane begins to leave now; the promise resolves once the frame that shows it has been drawn. */
function startExit(model: LayoutModel, nodeId: string, trace: CloseTrace): { drawn: Promise<void> } {
    beginLeaving(model, nodeId);
    trace.mark("exit");
    return { drawn: controlFramePainted() };
}

/** The nodes of each layout whose close is under way (`closeNode`). */
const closingNodes = new WeakMap<LayoutModel, Set<string>>();

/** A floating (ephemeral) pane is not in the tree: it closes by itself. */
async function closeEphemeralNode(model: LayoutModel, nodeId: string): Promise<void> {
    // TODO: clean up the ephemeral node handling
    const ephemeralNode = model.getter(model.ephemeralNode);
    if (ephemeralNode?.id !== nodeId) {
        console.error("unable to close node, cannot find it in tree", nodeId);
        return;
    }
    model.setter(model.ephemeralNode, undefined);
    model.treeState.focusedNodeId = undefined;
    model.updateTree(false);
    model.setter(model.localTreeStateAtom, { ...model.treeState });
    sendViewIntent(model);
    clearLeafRevealGate(nodeId);
    await model.onNodeDelete?.(ephemeralNode.data);
}

async function closeNodeOnce(
    model: LayoutModel,
    nodeId: string,
    opts: { confirmed?: boolean; paintFirst?: boolean } | undefined,
    trace: CloseTrace,
    exit?: { drawn: Promise<void> }
) {
    const nodeToDelete = findNode(model.treeState.rootNode, nodeId);
    if (!nodeToDelete) {
        await closeEphemeralNode(model, nodeId);
        return;
    }

    // One confirmation for the whole pane, when something in it is still
    // running (SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md §4.6).
    let closingData = nodeToDelete.data;
    if (model.beforeNodeDelete && !opts?.confirmed) {
        const membersAsked = effectiveStack(nodeToDelete.data).join("\n");
        const proceed = await askBeforeClose(model, nodeToDelete.data, trace, {
            // While a person is asked the pane stays: its exit, begun in the click, is taken back.
            pause: () => {
                endClosing(model, nodeId);
                if (exit) endLeaving(model, nodeId);
            },
            resume: () => {
                beginClosing(model, nodeId, effectiveStack(nodeToDelete.data).length);
                if (exit) Object.assign(exit, startExit(model, nodeId, trace));
            },
        });
        if (!proceed) return;
        // The tree may have changed while the prompt was open (a backend
        // push, the orphan reaper, another close). Close only what the user
        // confirmed: the same pane, with the same members. Compared by node
        // id and members, NOT object identity — `balanceNode` collapses a
        // single-child container by copying the leaf's id/data onto its
        // parent, so an unrelated close elsewhere swaps the object while the
        // pane itself is unchanged (reagent P1 on #3422).
        const current = findNode(model.treeState.rootNode, nodeId);
        if (!current?.data || effectiveStack(current.data).join("\n") !== membersAsked) return;
        closingData = current.data;
    }

    // The exit began in the click (`closeNode`); the tree change waits for the frame that shows it, which a guard that
    // took a while has long drawn.
    if (exit) {
        // The tabs that passed the guards, as text: a pane's data is changed in place, so the object cannot say it.
        const approvedMembers = effectiveStack(closingData).join("\n");
        await exit.drawn;
        // Gone meanwhile (a push from the backend, another close): nothing left to take out. A tab that joined the
        // pane while the frame was drawn was never confirmed: the pane stays (its exit ends with the close).
        const now = findNode(model.treeState.rootNode, nodeId);
        if (!now?.data || effectiveStack(now.data).join("\n") !== approvedMembers) return;
    }
    // The last pane of a floating window: out of the tree, its window is hidden in this task, before an empty frame.
    const lastPane = model.treeState.rootNode?.id === nodeId;
    // The send and the caret move wait for the paint.
    const hold = <T,>(fn: () => T): T => (opts?.paintFirst ? deferToAfterPaint(fn) : fn());
    if (nodeId === model.magnifiedNodeId) {
        // Not focused: focusing the pane about to be deleted only to lose the
        // caret again. The survivor gets it from the selection observer.
        // SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md R5.
        hold(() => magnifyNodeToggle(model, nodeId, true, false));
    }
    const deleteAction: LayoutTreeDeleteNodeAction = {
        type: LayoutTreeActionType.DeleteNode,
        nodeId: nodeId,
    };
    // The reducer takes the pane out of the tree and then commits the tree, which runs every computation that
    // reads it. One of those throwing leaves the reducer's caller with an error and the tree already changed:
    // stopping here would close the pane on this page and never tell the backend. So the close is judged by where
    // the pane is, not by whether the commit was clean: gone from the tree means it goes on to the backend and
    // reports the error after; still in the tree means nothing changed and the error is the close's own.
    let commitError: unknown;
    try {
        hold(() => {
            blockHoverPanels();
            model.treeReducer(deleteAction);
        });
    } catch (err) {
        if (findNode(model.treeState.rootNode, nodeId)) throw err;
        commitError = err;
        console.error(`[layout] a binding threw while pane ${nodeId.slice(0, 4)} left the tree; closing it in the backend anyway`, err);
    }
    trace.mark("reducer");
    const emptied = lastPane && !findNode(model.treeState.rootNode, nodeId);
    if (emptied) hideThisFloater();
    afterFrame(() => trace.mark("gone"));
    // Drop any leaf reveal-gate bookkeeping keyed on this now-gone node id
    // — otherwise tab-reveal.ts's per-node Maps grow unboundedly over a
    // long-running session (reagent's review of PR #2761).
    clearLeafRevealGate(nodeId);

    await deleteInBackend(model, closingData, trace, { paintFirst: opts?.paintFirst, emptied });
    if (commitError !== undefined) throw commitError;
}

/** srv is asked after the frame that shows the pane gone, and after the layout's own send queued by the delete. */
async function deleteInBackend(model: LayoutModel, data: TabLayoutData, trace: CloseTrace, how: { paintFirst?: boolean; emptied: boolean }) {
    try {
        if (how.paintFirst) await controlPaintPassed(model, "closePane");
        await model.onNodeDelete?.(data);
        trace.mark("closePane");
    } catch (err) {
        trace.mark("failed");
        // A floating window this close emptied was hidden: it has to come back with its pane.
        if (how.emptied && floaterLabelOfThisPage()) bringBackFloaterPane(model, data);
        throw err;
    }
}

/**
 * The close of a floating window's last pane failed after the window was hidden: put the pane back and show the window,
 * or the pane, maybe a running agent, goes on where nobody can see it. `onNodeDelete` has said why.
 */
function bringBackFloaterPane(model: LayoutModel, data: TabLayoutData): void {
    const node = newLayoutNode(undefined, undefined, undefined, data);
    model.treeReducer({ type: LayoutTreeActionType.InsertNode, node, magnified: false, focused: true } as LayoutTreeInsertNodeAction);
    showThisFloater();
}

/**
 * Shorthand function for closing the focused node in a layout.
 * @param model The LayoutModel instance.
 */
export async function closeFocusedNode(model: LayoutModel) {
    await closeNode(model, model.focusedNodeId);
}

/**
 * Create a new ephemeral (floating) node.
 * @param model The LayoutModel instance.
 * @param blockId The block ID for the new ephemeral node.
 */
export function newEphemeralNode(model: LayoutModel, blockId: string) {
    if (model.getter(model.ephemeralNode)) {
        closeNode(model, model.getter(model.ephemeralNode).id);
    }

    const ephemeralNode = newLayoutNode(undefined, undefined, undefined, { blockId });
    model.setter(model.ephemeralNode, ephemeralNode);

    const addlProps = model.getter(model.additionalProps);
    const leafs = model.getter(model.leafs);
    const boundingRect = model.getBoundingRect();
    const magnifiedNodeSizePct = model.getter(model.magnifiedNodeSizeAtom);
    updateEphemeralNodeProps(model, ephemeralNode, addlProps, leafs, magnifiedNodeSizePct, boundingRect);
    model.setter(model.additionalProps, addlProps);
    model.focusNode(ephemeralNode.id);
}

/**
 * Commit the ephemeral node into the tree as a regular node.
 * @param model The LayoutModel instance.
 */
export function addEphemeralNodeToLayout(model: LayoutModel) {
    const ephemeralNode = model.getter(model.ephemeralNode);
    model.setter(model.ephemeralNode, undefined);
    if (model.magnifiedNodeId) {
        magnifyNodeToggle(model, model.magnifiedNodeId, false);
    }
    model.lastEphemeralNodeId = ephemeralNode.id;
    if (ephemeralNode) {
        const action: LayoutTreeInsertNodeAction = {
            type: LayoutTreeActionType.InsertNode,
            node: ephemeralNode,
            magnified: false,
            focused: false,
        };
        model.treeReducer(action);
    }
}

/**
 * Compute ephemeral node geometry properties.
 * @param model The LayoutModel instance.
 * @param node The ephemeral node.
 * @param addlPropsMap The additional properties map to update.
 * @param leafs The leafs array to append to.
 * @param magnifiedNodeSizePct The magnified node size percentage.
 * @param boundingRect The bounding rect of the layout container.
 */
export function updateEphemeralNodeProps(
    model: LayoutModel,
    node: LayoutNode,
    addlPropsMap: Record<string, LayoutNodeAdditionalProps>,
    leafs: LayoutNode[],
    magnifiedNodeSizePct: number,
    boundingRect: Dimensions
) {
    const ephemeralNodeSizePct = model.magnifiedNodeId
        ? magnifiedNodeSizePct * magnifiedNodeSizePct
        : magnifiedNodeSizePct;
    const ephemeralNodeMarginPct = (1 - ephemeralNodeSizePct) / 2;
    const transform = setTransform(
        {
            top: boundingRect.height * ephemeralNodeMarginPct,
            left: boundingRect.width * ephemeralNodeMarginPct,
            width: boundingRect.width * ephemeralNodeSizePct,
            height: boundingRect.height * ephemeralNodeSizePct,
        },
        true,
        true,
        "var(--z-layout-ephemeral)"
    );
    addlPropsMap[node.id] = { treeKey: "-1", transform };
    leafs.push(node);
}

/**
 * When a layout is modified and only one leaf is remaining, ensure it is no longer magnified. A maximize that names
 * a pane the layout no longer holds ends too, whatever else is left: it would hide every pane that is.
 * @param model The LayoutModel instance.
 * @param leafOrder The new leaf order array.
 * @param addlProps The new additional properties object for all leafs.
 */
export function validateMagnifiedNode(
    model: LayoutModel,
    leafOrder: LeafOrderEntry[],
    addlProps: Record<string, LayoutNodeAdditionalProps>
) {
    const magnified = model.treeState.magnifiedNodeId;
    if (magnified && !leafOrder.some((entry) => entry.nodeid === magnified)) {
        model.treeState.magnifiedNodeId = undefined;
        model.magnifiedNodeId = undefined;
    }
    if (leafOrder.length == 1) {
        const lastLeafId = leafOrder[0].nodeid;
        model.treeState.magnifiedNodeId = undefined;
        model.magnifiedNodeId = undefined;

        // Unset the transform for the sole leaf.
        if (addlProps.hasOwnProperty(lastLeafId)) addlProps[lastLeafId].transform = undefined;
    }
}
