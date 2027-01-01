// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the Kanban pane passes the board (kanban-instance.tsx). The board fills its container
// (`.kanban-pane`: a flex column with a definite width and height) and measures its own width, so the
// pane needs no knowledge of it.

import type { SortStore } from "./kanban-sort";

export interface KanbanSectionProps {
    /** The pane is shown: pauses polling when false. */
    visible: boolean;
    /** A task id to open (the held-task chip asks for it, `kanban:open` in the pane's meta). */
    openRequest: string | null;
    /** Pane meta `deeplink:focus`: the request is a person's own link, so the task it opens takes focus (G13). */
    openFocus?: boolean;
    onOpenHandled(): void;
    /** Feeds the title and the Needs-you badge. */
    onNeedsCount(n: number): void;
    /** Pane meta `kanban:lanes`: the lanes view on or off. */
    lanes: boolean;
    onLanes(on: boolean): void;
    /** Pane meta `kanban:collapsed`: the columns folded to a strip, by id. */
    collapsed: string[];
    onCollapsed(ids: string[]): void;
    /** Pane meta `kanban:sort`: per board, per stage, `<key>:<asc|desc>` (kanban-sort.ts). */
    sorts?: SortStore;
    onSort?(sorts: SortStore): void;
    /** Pane meta `kanban:focus-stage`: a stage source to show alone, once (cleared when applied). */
    focusStage?: string | null;
    onFocusStageApplied?(): void;
    /** Pane meta `kanban:waits`: the "waits on" filter (kanban-columns WAITS_FILTERS), "" for none. */
    waits?: string;
    onWaits?(w: string): void;
    /** Pane meta `kanban:board`: the board shown, by slug (none: the default board). */
    board: string | null;
    onBoard(slug: string): void;
    /** Pane meta `kanban:view`: Tasks or Epics, as used last; none until someone picks. */
    view?: string | null;
    onView?(view: string): void;
    /** The pane this board is in: its open card and board are a place the window's Back and Forward walk (place-sources.ts). */
    placeBlockId?: string;
    /** Where a card's agent opens; without it the agent's own pane is revealed (`revealBlock`). */
    onOpenAgent?(blockId: string): void;
}
