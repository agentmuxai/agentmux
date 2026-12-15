// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Agent panes a tab lists but its layout has no node for ("strays"). Nothing on screen can reach one: it runs, the
 * Swarm lists it, and opening it fails with "the tab did not show it in time". srv's own sweep parks such a pane after a
 * while; until then, and for the person who is looking at the tab, the pane is given a node of its own here, once the
 * layout is quiet and the pane has stayed unplaced past the time a pane being placed takes.
 */

import { isParkedMeta } from "@/app/store/agent-parked";
import { MOS } from "@/app/store/global";
import { createEffect, onCleanup } from "solid-js";
import { isLayoutQuiet } from "./layoutIntents";
import type { LayoutModel } from "./layoutModel";
import { newLayoutNode } from "./layoutNode";
import { LayoutTreeActionType, type LayoutTreeInsertNodeAction } from "./types";

/** How long a pane may be unplaced before it is taken for a stray: a pane being placed has its node well within it. */
export const STRAY_GRACE_MS = 2500;
/** How many more looks a busy layout (a drag, an edit on its way to srv) is given before this gives up until the tab changes. */
const BUSY_RETRIES = 4;

/** What the heal reads of a block: its meta, and whether it is a pane of the tab (not a sub-block of another block). */
export interface StrayCandidate {
    blockId: string;
    meta?: Record<string, unknown>;
    parentOref?: string;
}

/** The blocks of `candidates` that are agent panes of `tabId` with no node (`hasNode`) in its layout, and not parked. */
export function strayAgentPanes(tabId: string, candidates: StrayCandidate[], hasNode: (blockId: string) => boolean): string[] {
    return candidates
        .filter((c) => c.meta?.["view"] === "agent" && !isParkedMeta(c.meta) && !c.meta?.["agent:historyTabFor"])
        .filter((c) => !c.parentOref || c.parentOref === `tab:${tabId}`)
        .filter((c) => !hasNode(c.blockId))
        .map((c) => c.blockId);
}

/** Give each stray of the tab a node (a normal insert); the ids it did. Not before the layout has a tree to put them in. */
export function healStrayPanes(model: LayoutModel, tab: Tab): string[] {
    if (!model.treeState?.rootNode) return [];
    const candidates = (tab.blockids ?? []).map((blockId) => {
        const block = MOS.getObjectValue<Block>(MOS.makeORef("block", blockId));
        return block ? { blockId, meta: block.meta, parentOref: block.parentoref } : { blockId };
    });
    // A block not loaded yet says nothing about itself: it is looked at again, not adopted.
    const known = candidates.filter((c) => c.meta);
    const strays = strayAgentPanes(tab.oid, known, (blockId) => model.getNodeByBlockId(blockId)?.id != null);
    for (const blockId of strays) {
        console.warn(`[layout] adopted a pane the tab lists but its layout had no node for: block=${blockId} tab=${tab.oid}`);
        const insert: LayoutTreeInsertNodeAction = {
            type: LayoutTreeActionType.InsertNode,
            node: newLayoutNode(undefined, undefined, undefined, { blockId }),
            magnified: false,
            focused: false,
        };
        model.treeReducer(insert);
    }
    return strays;
}

/** Look at the tab's strays whenever its block list changes (and once when it first shows), after the grace. */
export function useStrayPaneHealing(model: LayoutModel, tabAtom: () => Tab): void {
    createEffect(() => {
        const tab = tabAtom();
        if (!tab || !model) return;
        void (tab.blockids ?? []).length;
        let tries = 0;
        let timer: ReturnType<typeof setTimeout> | undefined;
        const look = () => {
            timer = undefined;
            if (model.disposed) return;
            if (!isLayoutQuiet(model) && tries++ < BUSY_RETRIES) {
                timer = setTimeout(look, STRAY_GRACE_MS);
                return;
            }
            if (isLayoutQuiet(model)) healStrayPanes(model, tab);
        };
        timer = setTimeout(look, STRAY_GRACE_MS);
        onCleanup(() => timer && clearTimeout(timer));
    });
}
