// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The palette's task entries (SPEC_COMMAND_PALETTE_REACH_ANYTHING_2026_12_18
 * Phase 2): one per Kanban task, labelled with the task's title and its board
 * as the detail. Number, state and the agents it names are keywords; payloads
 * and bodies never enter the palette. Choosing one opens the Kanban at its
 * board with the card marked, through the one executor (`board-task` place).
 *
 * The board snapshot rides the Kanban's own shared follower (`followBoard`):
 * one subscription per window, handed the last board at once and re-read when
 * the queue changes — the palette adds no read of its own, and a keystroke
 * only ever searches the entries already built from it.
 */

import { createMemo, createSignal, onMount } from "solid-js";
import type { CommandEntry } from "@/app/store/command-registry";
import { followBoard } from "@/app/view/kanban/kanban-follow";
import type { KanbanBoard, KanbanTask } from "@/app/view/kanban/kanban-types";

/** The palette group task entries list under while browsing. */
export const TASKS_GROUP = "Tasks";

/** The board a task sits on, named for its detail line: the board's own name, falling back to its slug. */
function boardNameOf(board: KanbanBoard, task: KanbanTask): string {
    const slug = task.card.board;
    if (slug) return board.boards?.find((b) => b.slug === slug)?.name ?? slug;
    return board.boards?.find((b) => b.id === task.card.board_id)?.name ?? "";
}

function entryFor(board: KanbanBoard, task: KanbanTask): CommandEntry {
    const slug = task.card.board;
    const num = String(task.card.num);
    const dest =
        slug !== undefined
            ? { view: "kanban", place: "board-task", values: { board: slug, task: num } }
            : { view: "kanban", place: "task", values: { task: num } };
    const label = task.title || task.card.task_ref || `#${num}`;
    return {
        id: `task:${task.card.task_ref ?? num}`,
        label,
        category: TASKS_GROUP,
        icon: "table-columns",
        detail: boardNameOf(board, task) || undefined,
        keywords: [
            task.card.task_ref ?? "",
            `#${num}`,
            task.state,
            slug ?? "",
            task.target_agent_name ?? task.target_agent,
            task.claimed_by_name ?? task.claimed_by,
            task.holder?.display ?? task.holder?.name ?? "",
        ]
            .filter(Boolean)
            .join(" "),
        // The executor and its refusal notice load on first use: the palette's own graph stays the board data only.
        execute: async () => {
            const [{ openDestination }, { showRefusal }] = await Promise.all([
                import("@/app/deeplinks/open"),
                import("@/app/deeplinks/refusal-notice"),
            ]);
            const out = await openDestination(dest, { source: { kind: "person", via: "palette" } });
            showRefusal(out, label);
        },
    };
}

/** One entry per task on the board snapshot (none until the first board lands). */
export function taskEntries(board: KanbanBoard | null): CommandEntry[] {
    return board ? board.tasks.map((task) => entryFor(board, task)) : [];
}

const [snapshot, setSnapshot] = createSignal<KanbanBoard | null>(null);
let watching = false;

/** The palette's task entries, following the queue. Call inside a component. */
export function usePaletteTasks(): () => CommandEntry[] {
    onMount(() => {
        if (watching) return;
        watching = true;
        // For the life of the window, like the agents' watcher: the palette is kept mounted, and the
        // follower itself reads nothing while nobody follows — it starts at once here.
        followBoard({ onBoard: (board) => setSnapshot(board), index: true });
    });
    return createMemo(() => taskEntries(snapshot()));
}
