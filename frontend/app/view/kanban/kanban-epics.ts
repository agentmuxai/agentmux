// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban's epics (docs/specs/SPEC_KANBAN_EPICS_2026_12_31.md): srv's read of them
// (`kanban.list` with `epics_only`), which view the pane shows, and what the view is made of.

import { createEffect, createMemo, createSignal, onCleanup, type Accessor } from "solid-js";

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import { columnOf, isFinishedColumn, needsReason } from "./kanban-columns";
import type { KanbanEpic, KanbanTask } from "./kanban-types";

export type KanbanViewName = "tasks" | "epics";

export interface EpicsRead {
    /** Null until a read answers, and from an srv that has no epics. */
    epics: Accessor<KanbanEpic[] | null>;
    /** Why the last read failed: the view says so, and never shows that as "no epics". */
    error: Accessor<string | null>;
    answered: Accessor<boolean>;
    reload(): void;
}

/** Read with the board, not after it: at each read of the queue (`reads`), which its changes and polls already pace. */
export function useEpics(reads: () => unknown, visible: () => boolean): EpicsRead {
    const [epics, setEpics] = createSignal<KanbanEpic[] | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [answered, setAnswered] = createSignal(false);
    const [poked, setPoked] = createSignal(0);
    let sent = 0;
    let shown = 0;
    // A srv that answers with no epics at all has none to give: asking again at each read of the queue is waste.
    let absent = false;
    createEffect(() => {
        reads();
        poked();
        if (absent || !visible()) return;
        const mine = ++sent;
        // An answer that a later one has overtaken is dropped; one still awaited is not.
        const newest = () => mine > shown && ((shown = mine), true);
        void Promise.resolve()
            .then(() => RpcApi.KanbanListCommand(TabRpcClient, { epics_only: true }))
            .then((res) => {
                if (!newest()) return;
                setError(null);
                setAnswered(true);
                const fresh = (res as unknown as { epics?: KanbanEpic[] }).epics ?? null;
                absent = fresh === null;
                // The same epics again leave the view as it is.
                setEpics((old) => (JSON.stringify(old) === JSON.stringify(fresh) ? old : fresh));
            })
            .catch((e) => newest() && setError(e instanceof Error ? e.message : String(e)));
    });
    return { epics, error, answered, reload: () => void setPoked((n) => n + 1) };
}

/**
 * The view shown: the one used last, else Epics once there is one. Decided by the first read, so that an epic made
 * while someone reads the tasks doesn't move them.
 */
export function useKanbanView(
    read: EpicsRead,
    stored: () => string | null | undefined,
    onStore: (view: KanbanViewName) => void
) {
    const [own, setOwn] = createSignal<KanbanViewName | null>(null);
    createEffect(() => {
        const epics = read.epics();
        if (epics && own() === null && !stored()) setOwn(epics.length > 0 ? "epics" : "tasks");
    });
    const view = createMemo<KanbanViewName>(() => {
        // What was picked here wins: the pane's meta is written after the click.
        const wanted = own() ?? stored();
        // The frame shows at once and fills in. Only an srv that answers with no epics has nothing to put in it.
        const none = read.answered() && !read.epics() && !read.error();
        return wanted === "epics" && !none ? "epics" : "tasks";
    });
    const setView = (next: KanbanViewName) => {
        setOwn(next);
        onStore(next);
    };
    /** For a request that names something on the board: Tasks now, without changing the view used last. */
    const showTasks = () => void setOwn("tasks");
    return { view, setView, showTasks };
}

export type EpicSection = "waits" | "going" | "new";

/** Every task done and the epic still open. */
const allDone = (e: KanbanEpic) => e.done > 0 && e.doing === 0 && e.todo === 0;

/** The epic's task the person is wanted for, by the board's own Needs you; one that asks before one that stopped. */
function waitingTask(e: KanbanEpic, byId: ReadonlyMap<string, KanbanTask>): KanbanTask | undefined {
    const waiting = e.task_ids
        .flatMap((id) => byId.get(id) ?? [])
        .filter((t) => columnOf(t) === "needs" || (columnOf(t) === "review" && t.card.review_required));
    return waiting.find((t) => t.state === "blocked") ?? waiting[0];
}

// A finished epic is not put before the person until it can be closed.
export function sectionOf(e: KanbanEpic, byId: ReadonlyMap<string, KanbanTask>): EpicSection {
    // `waiting` is srv's count; the board also knows of a holder that stopped.
    if (e.waiting > 0 || waitingTask(e, byId)) return "waits";
    return e.done + e.doing > 0 ? "going" : "new";
}

/** The one line that matters: what waits on the person, else that all is done, else the next task. */
export type EpicLine =
    | { kind: "waits"; text: string }
    | { kind: "stopped"; reason: string; text: string }
    | { kind: "done" }
    | { kind: "next"; text: string }
    | { kind: "none" };

export function epicLine(e: KanbanEpic, byId: ReadonlyMap<string, KanbanTask>): EpicLine {
    const tasks = e.task_ids.flatMap((id) => byId.get(id) ?? []);
    const waiting = waitingTask(e, byId);
    if (waiting) {
        // A task whose holder stopped, or that failed, says why as its card does.
        const reason = waiting.state === "claimed" || waiting.state === "failed" ? needsReason(waiting) : null;
        if (reason) return { kind: "stopped", reason, text: waiting.title };
        return { kind: "waits", text: waiting.card.question || waiting.title };
    }
    if (allDone(e)) return { kind: "done" };
    const open = tasks.filter((t) => t.state !== "cancelled" && !isFinishedColumn(columnOf(t)));
    const next = open.find((t) => t.state === "claimed") ?? open[0];
    return next ? { kind: "next", text: next.title } : { kind: "none" };
}
