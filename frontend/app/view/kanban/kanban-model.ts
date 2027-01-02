// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban section's state: the board from srv (`kanban.list`), which the window's one follower of the queue
// (`kanban-follow.ts`) reads when the queue changes (`workqueue:changed`) and every 15 s while the section is visible,
// because a task an agent of another AgentMux on this computer moves raises no event here
// (SPEC_WARDEN_KANBAN_2026_10_20.md §7.3). Nothing is followed while the section is hidden: the Swarm keeps the
// section mounted.

import { createMemo, createSignal, type Accessor } from "solid-js";

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import { viewOfBoard } from "./kanban-boards";
import { followBoard, hasOlderFinished, loadOlderFinished, readBoardNow } from "./kanban-follow";
import type { KanbanActRequest, KanbanActResult, KanbanBoard, KanbanTask, KanbanTaskDetail } from "./kanban-types";

const POLL_MS = 15_000;

/** The task a request to open one names: its id, or its number as the operator sees it ("12", from the
 *  link agentmux://task/12). Exported for its test. */
export function taskForOpenRequest(tasks: readonly KanbanTask[], request: string): KanbanTask | undefined {
    return tasks.find((t) => t.id === request || String(t.card.num) === request);
}

const sameJson = (a: unknown, b: unknown): boolean => JSON.stringify(a) === JSON.stringify(b);

/** `old` when `fresh` says the same, so that what reads it has nothing to do. */
const kept = <T,>(old: T, fresh: T): T => (old === fresh || sameJson(old, fresh) ? old : fresh);

/** The new board, keeping each task, agent, list and map that didn't change, so the cards showing them stay
 *  mounted and untouched across a refresh: a focused card keeps focus, a drag keeps its source, an open drawer
 *  doesn't refetch. Exported for its test. */
export function keepUnchanged(prev: KanbanBoard | null, next: KanbanBoard): KanbanBoard {
    if (!prev) return next;
    const same = <T,>(old: T[], fresh: T[], key: (x: T) => string, equal: (a: T, b: T) => boolean = sameJson): T[] => {
        const byKey = new Map(old.map((x) => [key(x), x]));
        const out = fresh.map((x) => {
            const o = byKey.get(key(x));
            return o !== undefined && (o === x || equal(o, x)) ? o : x;
        });
        // The same things in the same order: the list is the one already shown.
        return out.length === old.length && out.every((x, i) => x === old[i]) ? old : out;
    };
    return {
        ...next,
        // The boards too, so the panel's rows (and a name being typed in one) stay mounted across a refresh.
        boards: next.boards && same(prev.boards ?? [], next.boards, (b) => b.id),
        // By row version when srv sends one: no serializing of every old and new task (megabytes on a busy board).
        tasks: same(prev.tasks, next.tasks, (t) => t.id, (a, b) => (a.v !== undefined && b.v !== undefined ? a.v === b.v : sameJson(a, b))),
        agents: same(prev.agents, next.agents, (a) => a.block_id),
        agent_colors: kept(prev.agent_colors, next.agent_colors),
        names: kept(prev.names, next.names),
    };
}

export class KanbanModel {
    /** What srv answered: the tasks of every board. */
    readonly everything: Accessor<KanbanBoard | null>;
    /** The selected board's tasks, with every board's info and the agents. */
    readonly board: Accessor<KanbanBoard | null>;
    /** Counts the reads of the queue, moved or not. */
    readonly reads: Accessor<number>;
    private readonly onRead: () => void;
    /** Why the last move or action was refused, or its detail failed to open: kept until the person dismisses
     *  it or the next action succeeds, so a poll or change-triggered read doesn't wipe the reason away. */
    readonly error: Accessor<string | null>;
    /** Why the board could not be read: cleared by the next successful read. */
    readonly loadError: Accessor<string | null>;
    private readonly setBoard: (b: KanbanBoard | null) => void;
    private readonly setError: (e: string | null) => void;
    private readonly setLoadError: (e: string | null) => void;
    private unfollow: (() => void) | null = null;

    /** `selected` is the board the pane shows, by slug (none: the default board). */
    constructor(selected: Accessor<string | null | undefined> = () => null) {
        const [everything, setBoard] = createSignal<KanbanBoard | null>(null);
        const [reads, setReads] = createSignal(0);
        this.reads = reads;
        this.onRead = () => void setReads((n) => n + 1);
        const [error, setError] = createSignal<string | null>(null);
        const [loadError, setLoadError] = createSignal<string | null>(null);
        this.everything = everything;
        this.board = createMemo(() => viewOfBoard(everything(), selected()));
        this.error = error;
        this.loadError = loadError;
        this.setBoard = setBoard;
        this.setError = setError;
        this.setLoadError = setLoadError;
    }

    /** Follow the queue while the section is shown; stop when it isn't. */
    setVisible(visible: boolean): void {
        if (visible && !this.unfollow) {
            // Every board's tasks in one answer: the pane shows one, and counts what needs the operator on each.
            this.unfollow = followBoard({
                onBoard: (board) => {
                    this.setBoard(keepUnchanged(this.everything(), board));
                    this.setLoadError(null);
                },
                onError: (e) => this.setLoadError(`Couldn't load the Kanban: ${String((e as Error)?.message ?? e)}`),
                onRead: this.onRead,
                pollMs: POLL_MS,
            });
        } else if (!visible && this.unfollow) {
            this.stop();
        }
    }

    private stop(): void {
        this.unfollow?.();
        this.unfollow = null;
    }

    /** Read the board now (a call while a read is running reads once more after it). */
    refresh(): Promise<void> {
        return readBoardNow();
    }

    /** Whether older finished tasks remain to page in. */
    hasOlderFinished = hasOlderFinished;

    /** Page in the next older finished tasks (done, cancelled, failed). */
    loadOlderFinished(limit?: number): Promise<void> {
        return loadOlderFinished(limit);
    }

    /** One of the operator's moves. Returns srv's answer, or null after showing why it failed. */
    async act(req: KanbanActRequest): Promise<KanbanActResult | null> {
        try {
            const res = await RpcApi.KanbanActCommand(TabRpcClient, req);
            this.setError(null);
            void this.refresh();
            return res;
        } catch (e) {
            this.setError(String((e as Error)?.message ?? e));
            return null;
        }
    }

    /** One task with its history, for the drawer. */
    async detail(id: string): Promise<KanbanTaskDetail | null> {
        try {
            return await RpcApi.KanbanTaskCommand(TabRpcClient, { id });
        } catch (e) {
            this.setError(`Couldn't open the task: ${String((e as Error)?.message ?? e)}`);
            return null;
        }
    }

    dismissError(): void {
        this.setError(null);
        this.setLoadError(null);
    }

    dispose(): void {
        this.stop();
    }
}
