// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The window's pinned pane as the page reads it (docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md §9). A pin is a
// flag the server keeps on the workspace (`pins`): the pane stays a pane of its own tab, in that tab's layout, and the
// other tabs show it at the place it has there. So everything about a pinned pane (its tab, its node, its size) is read
// from that tab's layout, and nothing here stores a second copy.

import { atoms, MOS } from "@/app/store/global";
import { getLayoutModelForTabById } from "@/layout/lib/layoutModelHooks";
import { effectiveStack } from "@/layout/lib/layoutStack";
import { createMemo, createRoot } from "solid-js";

export type PinnedPane = {
    /** The block the pin is on: one tab of the pane. */
    blockId: string;
    /** The window tab the pane belongs to. */
    tabId: string;
    /** The pane's node in that tab's layout; null until the layout holds it. */
    nodeId: string | null;
    /** Every tab of the pane: a pane with several tabs is pinned whole. */
    members: string[];
    /** The tab of the pane that shows now. */
    shownBlockId: string;
};

/** The tab of `tabIds` whose block list holds `blockId`. */
export function tabHolding(tabIds: readonly string[], blockId: string, blocksOf: (tabId: string) => readonly string[] | undefined): string | null {
    return tabIds.find((tabId) => blocksOf(tabId)?.includes(blockId)) ?? null;
}

function readPinnedPane(): PinnedPane | null {
    const ws = atoms.workspace?.();
    const pin = ws?.pins?.[0];
    if (!ws || !pin) return null;
    const tabIds = [...(ws.pinnedtabids ?? []), ...(ws.tabids ?? [])];
    const tabId = tabHolding(tabIds, pin.blockid, (id) => MOS.getMuxObjectAtom<Tab>(MOS.makeORef("tab", id))()?.blockids);
    if (!tabId) return null;
    const leaf = getLayoutModelForTabById(tabId)
        ?.leafs()
        .find((l) => effectiveStack(l.data).includes(pin.blockid));
    const members = leaf ? effectiveStack(leaf.data).filter(Boolean) : [pin.blockid];
    const shownBlockId = (leaf?.data?.activeBlockId && members.includes(leaf.data.activeBlockId) ? leaf.data.activeBlockId : undefined) ?? pin.blockid;
    return { blockId: pin.blockid, tabId, nodeId: leaf?.id ?? null, members, shownBlockId };
}

function same(a: PinnedPane | null, b: PinnedPane | null): boolean {
    if (a == null || b == null) return a === b;
    return a.blockId === b.blockId && a.tabId === b.tabId && a.nodeId === b.nodeId && a.shownBlockId === b.shownBlockId && a.members.join("\n") === b.members.join("\n");
}

let shared: (() => PinnedPane | null) | undefined;

/** The window's pinned pane, or null. Reactive, and computed once for every reader: it changes only when the pin, the
 *  pane's tab, its node or its tabs do. */
export function pinnedPane(): PinnedPane | null {
    shared ??= createRoot(() => createMemo(readPinnedPane, null, { equals: same }));
    return shared();
}

/** Whether the pane that holds `blockId` is pinned: the pin is on it, or on another tab of the same pane. */
export function paneIsPinned(blockId: string): boolean {
    return pinnedPane()?.members.includes(blockId) ?? false;
}
