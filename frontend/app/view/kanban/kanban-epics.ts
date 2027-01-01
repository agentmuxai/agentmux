// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban's epics (docs/specs/SPEC_KANBAN_EPICS_2026_12_31.md): srv's read of them
// (`kanban.list` with `epics_only`), which view the pane shows, and what the view is made of.

import { createEffect, createMemo, createSignal, onCleanup, type Accessor } from "solid-js";

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import { columnOf, isFinishedColumn } from "./kanban-columns";
import type { KanbanEpic, KanbanTask } from "./kanban-types";

export type KanbanViewName = "tasks" | "epics";

export interface EpicsRead {
    /** Null until a read answers, and from an srv that has no epics. */
    epics: Accessor<KanbanEpic[] | null>;
    /** Why the last read failed: the view says so, and never shows that as "no epics". */
    error: Accessor<string | null>;
    reload(): void;
}

/** Read again each time the board is, which srv's change events and the pane's poll already pace. */
export function useEpics(board: () => unknown, visible: () => boolean): EpicsRead {
    const [epics, setEpics] = createSignal<KanbanEpic[] | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [poked, setPoked] = createSignal(0);
    createEffect(() => {
        const loaded = board();
        poked();
        // Nothing to read for until the board itself has been.
        if (!visible() || !loaded) return;
        let live = true;
        onCleanup(() => (live = false));
        void Promise.resolve()
            .then(() => RpcApi.KanbanListCommand(TabRpcClient, { epics_only: true }))
            .then((res) => {
                if (!live) return;
                setError(null);
                const fresh = (res as unknown as { epics?: KanbanEpic[] }).epics ?? null;
                // The same epics again leave the view as it is.
                setEpics((old) => (JSON.stringify(old) === JSON.stringify(fresh) ? old : fresh));
            })
            .catch((e) => live && setError(e instanceof Error ? e.message : String(e)));
    });
    return { epics, error, reload: () => void setPoked((n) => n + 1) };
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
        // Nothing to show of epics and nothing wrong: an older srv, or the first read.
        if (wanted === "epics" && (read.epics() || read.error())) return "epics";
        return "tasks";
    });
    const setView = (next: KanbanViewName) => {
        setOwn(next);
        onStore(next);
    };
    return { view, setView };
}

export type EpicSection = "waits" | "going" | "new";

/** Every task done and the epic still open: the person is asked whether the goal was met. */
const allDone = (e: KanbanEpic) => e.done > 0 && e.doing === 0 && e.todo === 0;

/** The epic's task the person is wanted for, by the board's own Needs you; one that asks before one that stopped. */
function waitingTask(e: KanbanEpic, byId: ReadonlyMap<string, KanbanTask>): KanbanTask | undefined {
    const waiting = e.task_ids
        .flatMap((id) => byId.get(id) ?? [])
        .filter((t) => columnOf(t) === "needs" || (columnOf(t) === "review" && t.card.review_required));
    return waiting.find((t) => t.state === "blocked") ?? waiting[0];
}

export function sectionOf(e: KanbanEpic, byId: ReadonlyMap<string, KanbanTask>): EpicSection {
    // `waiting` is srv's count; the board also knows of a holder that stopped.
    if (e.waiting > 0 || waitingTask(e, byId) || allDone(e)) return "waits";
    return e.done + e.doing > 0 ? "going" : "new";
}

/** The one line that matters: what waits on the person, else that all is done, else the next task. */
export type EpicLine = { kind: "waits"; text: string } | { kind: "done" } | { kind: "next"; text: string } | { kind: "none" };

export function epicLine(e: KanbanEpic, byId: ReadonlyMap<string, KanbanTask>): EpicLine {
    const tasks = e.task_ids.flatMap((id) => byId.get(id) ?? []);
    const waiting = waitingTask(e, byId);
    if (waiting) return { kind: "waits", text: waiting.card.question || waiting.title };
    if (allDone(e)) return { kind: "done" };
    const open = tasks.filter((t) => t.state !== "cancelled" && !isFinishedColumn(columnOf(t)));
    const next = open.find((t) => t.state === "claimed") ?? open[0];
    return next ? { kind: "next", text: next.title } : { kind: "none" };
}
