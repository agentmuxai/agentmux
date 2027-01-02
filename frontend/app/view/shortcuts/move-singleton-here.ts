// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A tile for a singleton view in a fresh pane, when a pane of that view is already open in this window: the open pane
 * moves here, the same block with all its state, and this pane (the question) closes. The person asked for the view
 * here, so it is here, not where it was.
 *
 * How it gets here depends on where it is:
 *  - a lone, shown pane of this tab: the two panes swap places (a layout swap), so it takes exactly this pane's slot;
 *  - a member of a stack of in-pane tabs or a minimized pane in this tab, or this pane is itself in a stack: it joins this pane's tabs and
 *    this pane's own tab closes, so it is the pane's visible tab;
 *  - in another window tab (stacked, minimized or lone there): the one cross-tab move (the pane-tab drag's) takes it
 *    out of that tab and in as a tab of this pane, and once it has arrived this pane's own tab closes. A tab it leaves
 *    empty stays, empty, as when its last pane is dragged out.
 *
 * Another window's pane is not moved: a singleton is per window (`paneScope`), so that one is another window's own.
 * Every other way of opening the view (palette, menu, widget bar) keeps what it does.
 *
 * All of it happens in the window tab that holds this pane, not the one on screen: the person can go to another tab
 * while a pane is waited for.
 */

import { mayMoveTabs } from "@/app/element/pane-tab-move-guard";
import { atoms } from "@/app/store/global";
import { closeBlockInStack, getLayoutModelForTabById, moveBlockInStack, tabOfBlock } from "@/layout/index";
import { effectiveStack } from "@/layout/lib/stackMembers";
import { LayoutTreeActionType, type LayoutTreeSwapNodeAction } from "@/layout/lib/types";
import { findOpenBlockByView, showBlockInPane } from "@/app/util/reveal-block";
import { redockFloaterPane } from "@/app/workspace/floater-panes";
import { Logger } from "@/util/logger";

/** How long a pane moved from another tab is waited for before the move is called failed (the layout update arrives after the RPC). */
const ARRIVAL_WAIT_MS = 3000;
const ARRIVAL_POLL_MS = 40;

/** What the move reads and does, so the decision can be tested without a window. */
export interface MoveHereDeps {
    /** The block of a pane of `view` open in this window, or null. */
    findOpen(view: string): Promise<string | null>;
    /** The layout leaf of a lone, shown pane of this tab holding `blockId`; undefined for one in a stack, minimized, in another tab or none. */
    loneNodeId(blockId: string): string | undefined;
    /** Whether a pane of this tab's layout holds `blockId` (alone or in a stack). */
    inThisTab(blockId: string): boolean;
    swap(nodeId1: string, nodeId2: string): void;
    /** Make `openBlockId` a tab of the pane holding `ownBlockId`, both in this tab; false when the layout refuses. */
    joinHere(openBlockId: string, ownBlockId: string): boolean;
    /** Move `openBlockId` from its other window tab in as a tab of the pane holding `ownBlockId`, and wait for it to arrive; false when it did not. */
    fromOtherTab(openBlockId: string, ownBlockId: string): Promise<boolean>;
    /** Show and focus the pane `blockId` after the move (a minimized one is restored). */
    show(blockId: string): void;
}

/** Resolves true once `arrived()` does, polling; false after `waitMs`. */
export async function waitForArrival(arrived: () => boolean, waitMs = ARRIVAL_WAIT_MS, pollMs = ARRIVAL_POLL_MS): Promise<boolean> {
    for (let waited = 0; waited <= waitMs; waited += pollMs) {
        if (arrived()) return true;
        await new Promise((resolve) => setTimeout(resolve, pollMs));
    }
    return false;
}

/** The window tab that holds the pane `blockId`, which stays the same wherever the person goes. */
const tabHolding = (blockId: string): string => tabOfBlock(blockId) ?? atoms.activeTabId();

/** Closes the pane tab `blockId`, in the window tab that holds it. */
export async function closeInOwnTab(blockId: string): Promise<void> {
    const model = getLayoutModelForTabById(tabHolding(blockId));
    const node = model.getNodeByBlockId(blockId);
    if (node) await closeBlockInStack(model, node.id, blockId);
}

/** The move's reads and writes, all of them on the layout of the window tab `tabId`. */
const depsForTab = (tabId: string): MoveHereDeps => ({
    findOpen: (view) => findOpenBlockByView(view),
    loneNodeId(blockId) {
        const node = getLayoutModelForTabById(tabId).getNodeByBlockId(blockId);
        if (node?.id == null || node.data == null) return undefined;
        // A minimized pane is a strip beside its neighbours, not a slot: swapped with a pane, it takes the layout apart.
        if (node.minimized) return undefined;
        return effectiveStack(node.data).length > 1 ? undefined : node.id;
    },
    inThisTab: (blockId) => getLayoutModelForTabById(tabId).getNodeByBlockId(blockId)?.id != null,
    swap(nodeId1, nodeId2) {
        const action: LayoutTreeSwapNodeAction = { type: LayoutTreeActionType.Swap, node1Id: nodeId1, node2Id: nodeId2 };
        getLayoutModelForTabById(tabId).treeReducer(action);
    },
    joinHere: (openBlockId, ownBlockId) => moveBlockInStack(getLayoutModelForTabById(tabId), openBlockId, ownBlockId, "end", true),
    async fromOtherTab(openBlockId, ownBlockId) {
        const model = getLayoutModelForTabById(tabId);
        const sourceTabId = tabOfBlock(openBlockId);
        const workspaceId = atoms.workspace()?.oid;
        if (!sourceTabId || !workspaceId || sourceTabId === tabId) return false;
        try {
            await redockFloaterPane(
                { blockId: openBlockId, members: [openBlockId], activeBlockId: openBlockId },
                { tabId: sourceTabId, workspaceId },
                { tabId, workspaceId },
                { blockId: ownBlockId, dir: null, asTab: true }
            );
        } catch (e) {
            Logger.warn("shortcuts", "moving the open singleton here failed", { openBlockId, sourceTabId, targetTabId: tabId, error: String(e) });
            return false;
        }
        // srv answers before this window's layout has the pane: its own tab must not close until it is there.
        return waitForArrival(() => model.getNodeByBlockId(openBlockId)?.id != null);
    },
    show(blockId) {
        const model = getLayoutModelForTabById(tabId);
        const node = model.getNodeByBlockId(blockId);
        if (node?.id == null) return;
        showBlockInPane(model, node, blockId);
        // Not once the person has left the tab: nothing there is theirs to focus now.
        if (atoms.activeTabId() === tabId) model.focusNode(node.id);
    },
});

/**
 * Moves the open pane of `view` to the pane `ownBlockId`, then runs `closeOwn` (this pane's own tab). False, with
 * nothing changed, when there is no open pane to move here, or the move could not be made. "kept" when the person keeps
 * typed text that the move would lose: nothing changed, and there is nothing else to do.
 */
export async function moveOpenPaneHere(
    ownBlockId: string,
    view: string,
    closeOwn: () => Promise<void>,
    deps: MoveHereDeps = depsForTab(tabHolding(ownBlockId))
): Promise<boolean | "kept"> {
    const openBlockId = await deps.findOpen(view);
    if (openBlockId == null || openBlockId === ownBlockId) return false;
    const ownNodeId = deps.loneNodeId(ownBlockId);
    const openNodeId = deps.loneNodeId(openBlockId);
    if (ownNodeId != null && openNodeId != null) {
        deps.swap(ownNodeId, openNodeId);
    } else if (!(await mayMoveTabs([openBlockId]))) {
        // It would be built again here, and the person keeps what is typed in it: it stays where it is.
        return "kept";
    } else if (deps.inThisTab(openBlockId)) {
        if (!deps.joinHere(openBlockId, ownBlockId)) return false;
    } else if (!(await deps.fromOtherTab(openBlockId, ownBlockId))) {
        return false;
    }
    await closeOwn();
    deps.show(openBlockId);
    return true;
}
