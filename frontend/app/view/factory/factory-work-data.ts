// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The work of the factories: the tasks on their boards, each with the steps it went through (`kanban.list` with
// `steps`). Read, never copied. Read when the tab opens, when the factories or the time range change, and after the work
// queue moves, at most once a wait. Nothing is read while the pane is not in front; what was missed is read on return.

import { createEffect, createMemo, createSignal, on, onCleanup, type Accessor } from "solid-js";

import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import { columnOf } from "../kanban/kanban-columns";
import type { KanbanBoardInfo, KanbanTask } from "../kanban/kanban-types";
import { endedAt } from "../kanban/task-steps";

export type WorkResult = "queued" | "running" | "needs_attention" | "done" | "failed";

export type WorkBy = "manual" | "agent" | "automatic" | "unknown";

/** One task on a factory's board. */
export interface WorkItem {
    task: KanbanTask;
    board: KanbanBoardInfo;
    result: WorkResult;
    by: WorkBy;
    /** When work on it first began: its first step past waiting to be taken. Null while it hasn't. */
    startedAt: number | null;
    /** When it ended, or null. */
    endedAt: number | null;
    who: string;
}

const DAY_MS = 24 * 60 * 60 * 1000;

/** How far back finished work is read; 0 for all of it. */
export const RANGES: readonly { id: string; ms: number }[] = [
    { id: "24h", ms: DAY_MS },
    { id: "7d", ms: 7 * DAY_MS },
    { id: "30d", ms: 30 * DAY_MS },
    { id: "all", ms: 0 },
];

/** How long a read waits after the work queue moves: it moves often. */
export const WORK_REREAD_MS = 5_000;

/** How often a running bar is drawn further. */
const NOW_TICK_MS = 30_000;

function resultOf(t: KanbanTask): WorkResult {
    if (t.state === "failed" || t.state === "cancelled") return "failed";
    if (t.state === "done") return "done";
    if (t.state === "review" || columnOf(t) === "needs") return "needs_attention";
    return t.state === "claimed" ? "running" : "queued";
}

function byOf(kind: string): WorkBy {
    if (kind === "operator") return "manual";
    if (kind === "agent") return "agent";
    return kind === "other" ? "automatic" : "unknown";
}

export function workItem(task: KanbanTask, board: KanbanBoardInfo): WorkItem {
    const steps = task.steps ?? [];
    return {
        task,
        board,
        result: resultOf(task),
        by: byOf(task.card.requested_by_kind),
        startedAt: steps.find((s) => !s.ended && s.step !== "backlog" && s.step !== "specd")?.at ?? null,
        endedAt: endedAt(steps),
        who: task.claimed_by_name || task.claimed_by,
    };
}

/** The latest started first (or ended, with no start recorded), then the latest filed of those with neither. */
function order(a: WorkItem, b: WorkItem): number {
    const [at, bt] = [a.startedAt ?? a.endedAt, b.startedAt ?? b.endedAt];
    if ((at === null) !== (bt === null)) return at === null ? 1 : -1;
    return (bt ?? b.task.created_at) - (at ?? a.task.created_at);
}

/** The most finished tasks `kanban.list` answers with for one board (LIST_LIMIT). */
export const FINISHED_LIMIT = 500;

const FINISHED = ["done", "failed", "cancelled"];

/** The boards whose answer is full of finished tasks, so older ones may be missing. */
export function cutBoards(lists: readonly (readonly KanbanTask[])[], boards: readonly KanbanBoardInfo[]): string[] {
    return boards.filter((_, i) => (lists[i] ?? []).filter((t) => FINISHED.includes(t.state)).length >= FINISHED_LIMIT).map((b) => b.name);
}

export interface FactoryWorkRead {
    /** Null until the first read ends. */
    items: Accessor<WorkItem[] | null>;
    /** Why the last read failed, or "". */
    error: Accessor<string>;
    /** How many boards the items were read from: 0 before a read over any board has ended. */
    readFrom: Accessor<number>;
    now: Accessor<number>;
    /** The names of the boards whose finished tasks are not all listed. */
    cut: Accessor<string[]>;
}

export function useFactoryWorkItems(
    boards: Accessor<KanbanBoardInfo[]>,
    range: Accessor<string>,
    active: Accessor<boolean>,
    /** Also read this often, for what no queue event says (an agent starting to wait). */
    pollMs?: number
): FactoryWorkRead {
    const [items, setItems] = createSignal<WorkItem[] | null>(null);
    const [error, setError] = createSignal("");
    const [readFrom, setReadFrom] = createSignal(0);
    const [now, setNow] = createSignal(Date.now());
    const [cut, setCut] = createSignal<string[]>([]);
    let reads = 0;
    let waiting: ReturnType<typeof setTimeout> | undefined;

    const read = async (): Promise<void> => {
        const mine = ++reads;
        const asked = boards();
        const ms = RANGES.find((r) => r.id === range())?.ms ?? 0;
        const since = ms > 0 ? Date.now() - ms : 0;
        try {
            const lists = await Promise.all(
                asked.map((b) => RpcApi.KanbanListCommand(TabRpcClient, { board: b.slug, steps: true, finished_since: since }))
            );
            // A later read has started: its answer is the newer one.
            if (mine !== reads) return;
            setItems(lists.flatMap((list, i) => (list.tasks ?? []).map((t) => workItem(t, asked[i]))).sort(order));
            setCut(cutBoards(lists.map((list) => list.tasks ?? []), asked));
            setNow(Date.now());
            setError("");
            setReadFrom(asked.length);
        } catch (err) {
            if (mine === reads) setError(err instanceof Error ? err.message : String(err));
        }
    };

    // The boards by name, so a re-read of the factories with the same ones reads nothing again.
    const which = createMemo(() => `${range()}|${boards().map((b) => b.slug).join(",")}`);
    let missed = false;
    const readInFront = () => {
        missed = !active();
        if (!missed) void read();
    };
    createEffect(on(which, readInFront));
    createEffect(on(active, (inFront) => inFront && missed && readInFront(), { defer: true }));
    onCleanup(
        onMuxEvent(WpsEvent.WorkQueueChanged, () => {
            waiting ??= setTimeout(() => {
                waiting = undefined;
                readInFront();
            }, WORK_REREAD_MS);
        })
    );
    const tick = setInterval(() => setNow(Date.now()), NOW_TICK_MS);
    const poll = pollMs ? setInterval(readInFront, pollMs) : undefined;
    onCleanup(() => clearInterval(poll));
    onCleanup(() => {
        clearTimeout(waiting);
        clearInterval(tick);
    });

    return { items, error, now, cut, readFrom };
}
