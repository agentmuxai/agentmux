// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What the status bar and the Instance panel say about a floating pane: its name, and the pane type of the tab the
// floater has selected. A floater lives in a window of its own, so everything is read from the shared objects (window,
// workspace, tab, layout, block), never from that window's layout model.

import { getPaneTab, paneTabIconFor, paneTabLabelFor } from "@/app/store/pane-tab-registry";
import type { FloatingPaneEntry } from "@/app/store/global";
import { resolveFloatingPaneName } from "@/util/window-title";
import { findNodeByBlockId } from "@/layout/lib/layoutNode";

/** Reads a shared object by its reference: reactive when called inside a computation, a plain read otherwise. */
export type ReadObject = <T>(oref: string) => T | undefined;

/** Pane views whose label differs from the registry's, in a floater's name (the name predates the registry). */
const NAME_LABELS: Record<string, string> = {
    agent: "Agent",
    term: "Terminal",
    browser: "Browser",
    editor: "Editor",
    sysinfo: "System Info",
    drone: "Drone",
    swarm: "Swarm",
    help: "Help",
    warden: "Jobs",
    history: "History",
    audit: "Audit",
    vault: "Vault",
};

/** The tab a floater has selected: its first pane's visible tab (a pane with several tabs keeps the visible one in its leaf). */
export function selectedBlockId(root: { data?: TabLayoutData; children?: unknown[] } | undefined, blockIds: readonly string[]): string | undefined {
    const first = blockIds[0];
    if (!first) return undefined;
    const leaf = root ? findNodeByBlockId(root as Parameters<typeof findNodeByBlockId>[0], first) : undefined;
    const visible = leaf?.data?.blockId;
    return visible && blockIds.includes(visible) ? visible : first;
}

/** What a floater's window holds. */
export interface FloaterContents {
    workspaceName?: string;
    /** Every tab of the floater, across its panes. */
    blockIds: string[];
    /** The one the floater shows first. */
    selected?: Block;
}

export function readFloater(read: ReadObject, windowId: string | null | undefined): FloaterContents {
    const none: FloaterContents = { blockIds: [] };
    if (!windowId) return none;
    const win = read<MuxWindow>(`window:${windowId}`);
    if (!win?.workspaceid) return none;
    const ws = read<Workspace>(`workspace:${win.workspaceid}`);
    const tab = ws?.activetabid ? read<Tab>(`tab:${ws.activetabid}`) : undefined;
    const blockIds = tab?.blockids ?? [];
    const layout = tab?.layoutstate ? read<LayoutState>(`layout:${tab.layoutstate}`) : undefined;
    const id = selectedBlockId(layout?.rootnode, blockIds);
    return { workspaceName: ws?.name, blockIds, selected: id ? read<Block>(`block:${id}`) : undefined };
}

/** A floater's name: its selected tab's type, else its workspace's name, else its place in the list. */
export function floaterName(contents: FloaterContents, idx: number): string {
    const view = contents.selected?.meta?.view as string | undefined;
    return resolveFloatingPaneName({
        blockViewLabel: view ? (NAME_LABELS[view] ?? view) : undefined,
        workspaceName: contents.workspaceName,
        indexInOpenPanes: idx,
    });
}

/** The title of a tab as another window can know it: what its pane set, else its type's own title or label. */
export function tabTitle(block: Block | undefined): string {
    const meta = block?.meta;
    const view = meta?.view as string | undefined;
    const own = (meta?.["pane:label"] as string | undefined) || (meta?.["frame:title"] as string | undefined);
    return own || getPaneTab(view)?.title?.(meta) || paneTabLabelFor(view);
}

/** One floater as its status bar icon shows it. */
export interface FloaterChip {
    label: string;
    name: string;
    tabTitle: string;
    /** The icon's name in the pane type registry. */
    icon: string;
    /** The selected tab's identity colour: its own pick, its agent's, or its type's. None: the bar's own. */
    color?: string;
    tabCount: number;
}

export function floaterChip(
    read: ReadObject,
    entry: FloatingPaneEntry,
    idx: number,
    colorOf: (meta: Block["meta"] | undefined) => string | undefined
): FloaterChip {
    const contents = readFloater(read, entry.windowId);
    const meta = contents.selected?.meta;
    return {
        label: entry.label,
        name: floaterName(contents, idx),
        tabTitle: tabTitle(contents.selected),
        icon: paneTabIconFor(meta?.view as string | undefined),
        color: contents.selected ? colorOf(meta) : undefined,
        tabCount: contents.blockIds.length,
    };
}

/** The count a badge shows for a floater: nothing for one tab, "2" to "9", then "9+". */
export function tabCountBadge(count: number): string | undefined {
    if (count < 2) return undefined;
    return count > 9 ? "9+" : String(count);
}

/** The icon's words for a screen reader. */
export function chipLabel(chip: FloaterChip): string {
    return `Bring floating pane to the front: ${chip.name}, ${chip.tabTitle}`;
}
