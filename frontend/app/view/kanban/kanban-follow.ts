// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One follower of the task queue for every view of a window that shows the board (SPEC_KANBAN_PERFORMANCE_2026_12_13.md,
// section 1, step 2). The Kanban pane, the Atlas, the agent chips and the badge, and the task index the links use each
// listened for `workqueue:changed` and read the whole board on their own, so one change cost three or four reads within a
// few hundred milliseconds, each parsed on the UI thread. Now one subscription waits for the end of a burst, reads once,
// and hands the same answer to every follower. Nothing is subscribed or polled while nobody follows.
//
// Nobody looking, no reading (step 4): while the window is away (minimized or hidden) a change or a poll reads nothing,
// and the board is read once when the window comes back; while it is only watched (another window has the keys) the
// reads come a quarter as often. The level is the window-wide attention signal (`app/attention`).

import { attentionLevel, attentionPeriod, onAttention } from "@/app/attention/attention";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import { publishBoardTasks } from "./kanban-links";
import type { KanbanBoard } from "./kanban-types";

/** Wait this long for the rest of a burst of changes before reading the board. */
export const BURST_MS = 300;
/** The least time between two reads caused by changes, however fast the fleet moves tasks. */
export const MIN_GAP_MS = 1_000;
/** A burst of changes that never pauses is read after this long. */
export const MAX_BURST_MS = 2_000;

export interface BoardFollower {
    /** The board, every board's tasks, as srv answered. */
    onBoard: (board: KanbanBoard) => void;
    /** A read failed. The next change, poll or `readBoardNow` tries again. */
    onError?: (err: unknown) => void;
    /** Also read this often while following, for changes that raise no event here (another AgentMux's agents). */
    pollMs?: number;
}

const followers = new Set<BoardFollower>();
let unsub: (() => void) | null = null;
let timer: ReturnType<typeof setTimeout> | null = null;
let poll: ReturnType<typeof setInterval> | null = null;
let pollEvery = 0;
let inflight = false;
let again = false;
let lastDone = 0;
/** When the last read began: a poll's turn is measured from it, so a slow read does not make the next turn look too soon. */
let lastStart = 0;
let burstStart = 0;
let latest: KanbanBoard | null = null;
let unwatch: (() => void) | null = null;
/** A change or a poll came while nobody could see the board: it is read once when the window is seen again. */
let stale = false;

async function read(): Promise<void> {
    if (inflight) {
        again = true;
        return;
    }
    inflight = true;
    lastStart = Date.now();
    try {
        const board = await RpcApi.KanbanListCommand(TabRpcClient, { board: "all" });
        latest = board;
        publishBoardTasks(board);
        for (const f of [...followers]) f.onBoard(board);
    } catch (err) {
        for (const f of [...followers]) f.onError?.(err);
    } finally {
        inflight = false;
        lastDone = Date.now();
        if (again) {
            again = false;
            readAfterBurst();
        }
    }
}

/** Each change restarts the wait, so a burst is one read; one that goes on this long is read anyway. */
function readAfterBurst(): void {
    if (followers.size === 0) return;
    if (attentionLevel() === "away") {
        stale = true;
        return;
    }
    const now = Date.now();
    if (timer) {
        if (now - burstStart >= MAX_BURST_MS) return;
        clearTimeout(timer);
    } else {
        burstStart = now;
    }
    const wait = Math.max(BURST_MS, lastDone + (attentionPeriod(MIN_GAP_MS) ?? MIN_GAP_MS) - now);
    timer = setTimeout(readWhenDue, wait);
}

/** The wait is over: read, unless a read is running (it schedules the next one when it ends) or ran so lately that the gap is not. */
function readWhenDue(): void {
    timer = null;
    if (inflight) {
        again = true;
        return;
    }
    const early = lastDone + (attentionPeriod(MIN_GAP_MS) ?? MIN_GAP_MS) - Date.now();
    if (early > 0) {
        timer = setTimeout(readWhenDue, early);
        return;
    }
    void read();
}

/** Read now, for the operator's own move or a view that was just shown; a read already running reads once more after. */
export function readBoardNow(): Promise<void> {
    if (timer) clearTimeout(timer);
    timer = null;
    return read();
}

/** A poll's turn: skipped while the window is away, and while it is only watched unless that many times the period has passed. */
function pollTurn(): void {
    const period = attentionPeriod(pollEvery);
    if (period === null) {
        stale = true;
        return;
    }
    if (Date.now() - lastStart >= period - 50) void read();
}

function setPoll(): void {
    const every = Math.min(...[...followers].map((f) => f.pollMs ?? Infinity));
    if (every === pollEvery) return;
    pollEvery = every;
    if (poll) clearInterval(poll);
    poll = Number.isFinite(every) ? setInterval(pollTurn, every) : null;
}

/** The window is seen again after a change or a poll that went unread: one read, so the first thing seen is current. */
function onAttentionChange(next: string): void {
    if (next === "away") {
        if (timer) stale = true;
        if (timer) clearTimeout(timer);
        timer = null;
    } else if (stale) {
        stale = false;
        void readBoardNow();
    }
}

/** Get each new board the queue's changes cause, until the returned function is called. A board already read is handed
 *  over at once, and read again unless it is a second old. */
export function followBoard(follower: BoardFollower): () => void {
    followers.add(follower);
    if (!unsub) unsub = onMuxEvent(WpsEvent.WorkQueueChanged, readAfterBurst);
    if (!unwatch) unwatch = onAttention(onAttentionChange);
    setPoll();
    if (latest) follower.onBoard(latest);
    if (latest && attentionLevel() === "away") {
        // Nobody can see it yet: what was read is handed over, and the next look reads again.
        stale = true;
    } else if (!inflight && (!latest || Date.now() - lastDone >= MIN_GAP_MS)) {
        // A read already running reaches this follower too.
        void readBoardNow();
    }
    return () => {
        followers.delete(follower);
        setPoll();
        if (followers.size > 0) return;
        unsub?.();
        unsub = null;
        unwatch?.();
        unwatch = null;
        if (timer) clearTimeout(timer);
        timer = null;
        stale = false;
    };
}

/** For tests: forget every follower and the board read. */
export function resetBoardFollowing(): void {
    followers.clear();
    unsub?.();
    unsub = null;
    unwatch?.();
    unwatch = null;
    if (timer) clearTimeout(timer);
    if (poll) clearInterval(poll);
    timer = poll = null;
    pollEvery = 0;
    inflight = again = stale = false;
    lastDone = lastStart = burstStart = 0;
    latest = null;
}
