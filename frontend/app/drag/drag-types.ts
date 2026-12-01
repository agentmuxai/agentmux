// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pragmatic-dnd drag tags, in one place.
 * docs/specs/SPEC_DRAG_AND_DROP_CONSOLIDATION_2026_09_27.md §5.1.
 */

export const tileItemType = "TILE_ITEM";
export const tabItemType = "TAB_ITEM";
export const paneTabItemType = "PANE_TAB_ITEM";
/** A document tab (an Editor's or a Media pane's file): moves only between
 *  panes of the same type, and never tears off (PaneTabStrip's `docDrag`). */
export const docTabItemType = "DOC_TAB_ITEM";
/** A task card on the Kanban: dropped on a backlog group (who it waits for) or an agent
 *  (start it there); never a tile or a tab (SPEC_WARDEN_KANBAN_2026_10_20.md §6.10). */
export const kanbanCardItemType = "KANBAN_CARD";

type Tagged = { type?: unknown } | Record<string, unknown> | null | undefined;

const tagOf = (data: Tagged) => (data as { type?: unknown } | null | undefined)?.type;

export const isTileSource = (data: Tagged) => tagOf(data) === tileItemType;
export const isTabSource = (data: Tagged) => tagOf(data) === tabItemType;
export const isPaneTabSource = (data: Tagged) => tagOf(data) === paneTabItemType;

/**
 * The block ids a pane-tab drag carries when it carries several (a Ctrl/Cmd+click selection), else undefined.
 * The one reading of `blockIds` for every drop target: a pane's strip, a pane's body, a window tab.
 */
export function multiIdsOf(data: Record<string | symbol, unknown>): readonly string[] | undefined {
    const ids = data.blockIds;
    return Array.isArray(ids) && ids.length > 1 && ids.every((x) => typeof x === "string") ? (ids as string[]) : undefined;
}

/** What a document-tab drag carries (pragmatic-dnd's `source.data`). */
export interface DocTabDragData {
    type: typeof docTabItemType;
    tabId: string;
    docType: string;
    sourceBlockId: string;
}

export function asDocTabDragData(data: Record<string | symbol, unknown>): DocTabDragData | null {
    return data.type === docTabItemType &&
        typeof data.tabId === "string" &&
        typeof data.docType === "string" &&
        typeof data.sourceBlockId === "string"
        ? (data as unknown as DocTabDragData)
        : null;
}
