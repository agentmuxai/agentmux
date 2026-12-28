// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The lightweight Needs-you count follower for the widget-bar badge and the status bar. They need a number, not the
// board: srv's `counts_only` answer reads only the queue's state/holder columns and returns per-board counts plus the
// unavailable-holder groups an account episode can cover, so a window with no Kanban pane no longer fetches the whole
// board on every change and 30 s poll.

import { attentionLevel, attentionPeriod, onAttention } from "@/app/attention/attention";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import type { AccountAvailability } from "@/types/rpc/AccountAvailability";

import type { KanbanCountsAnswer, KanbanNeedsCounts, KanbanTask } from "./kanban-types";

export const COUNTS_BURST_MS = 300;
export const COUNTS_MIN_GAP_MS = 1_000;
const MAX_BURST_MS = 2_000;
const DEFAULT_POLL_MS = 30_000;

/** One unavailable-holder group from srv: the identifiers an account episode can cover, and its per-board counts. */
export interface KanbanUnavailableGroup {
    block_id?: string;
    uid?: string;
    claimed_by_uid?: string;
    counts?: Record<string, number>;
    count?: number;
}

type CoveringEpisode = Pick<AccountAvailability, "agent_ids" | "block_ids">;

function coveredByEpisode(group: KanbanUnavailableGroup, episodes: readonly CoveringEpisode[]): boolean {
    const uids = [group.uid, group.claimed_by_uid].filter((u): u is string => !!u);
    return episodes.some(
        (e) =>
            (!!group.block_id && e.block_ids.includes(group.block_id)) ||
            uids.some((u) => e.agent_ids.includes(u))
    );
}

/** Per-board Needs-you counts from a counts_only answer, subtracting unavailable holders an episode covers. */
export function needsByBoardFromCounts(
    counts: KanbanNeedsCounts | null | undefined,
    episodes: readonly CoveringEpisode[] = []
): Record<string, number> {
    const out: Record<string, number> = { ...(counts?.needs_by_board ?? {}) };
    for (const group of counts?.unavailable ?? []) {
        if (coveredByEpisode(group, episodes)) continue;
        for (const [slug, n] of Object.entries(group.counts ?? {})) {
            out[slug] = (out[slug] ?? 0) + n;
        }
    }
    return out;
}

/** The same total the board path computes: regular needs, uncovered unavailable holders, and one per account episode. */
export function needsCountFromCounts(
    counts: KanbanNeedsCounts | null | undefined,
    episodes: readonly CoveringEpisode[] = []
): number {
    const byBoard = needsByBoardFromCounts(counts, episodes);
    let total = episodes.length;
    for (const n of Object.values(byBoard)) total += n;
    return total;
}

export interface CountsFollower {
    /** `tasks` are the counted ones, when a follower wants them and srv sends them; else null. */
    onCounts: (counts: KanbanNeedsCounts, tasks: KanbanTask[] | null) => void;
    onError?: (err: unknown) => void;
    pollMs?: number;
    /** Also wants the counted tasks (the status bar's open tasks panel): reads ask for them while one does. */
    wantsTasks?: boolean;
}

const followers = new Set<CountsFollower>();
let unsub: (() => void) | null = null;
let unwatch: (() => void) | null = null;
let timer: ReturnType<typeof setTimeout> | null = null;
let poll: ReturnType<typeof setInterval> | null = null;
let pollEvery = 0;
let inflight = false;
let again = false;
let lastDone = 0;
let lastStart = 0;
let burstStart = 0;
let latest: KanbanNeedsCounts | null = null;
let latestTasks: KanbanTask[] | null = null;
let signature = "";
let stale = false;

function tasksWanted(): boolean {
    return [...followers].some((f) => f.wantsTasks);
}

async function read(): Promise<void> {
    if (inflight) {
        again = true;
        return;
    }
    inflight = true;
    lastStart = Date.now();
    const withTasks = tasksWanted();
    try {
        const answer = (await RpcApi.KanbanListCommand(TabRpcClient, {
            board: "all",
            counts_only: true,
            ...(withTasks ? { needs_tasks: true } : {}),
        })) as unknown as KanbanCountsAnswer;
        const counts = answer.counts ?? { needs_by_board: {}, unavailable: [] };
        latest = counts;
        // One answer carries the number and its tasks, so the two can't disagree.
        latestTasks = (withTasks && answer.tasks) || null;
        const next = JSON.stringify([counts, latestTasks?.map((t) => [t.id, t.v]) ?? null]);
        if (next !== signature) {
            signature = next;
            for (const f of [...followers]) f.onCounts(counts, latestTasks);
        }
    } catch (err) {
        // The next good answer is news again, whatever it says.
        latestTasks = null;
        signature = "";
        for (const f of [...followers]) f.onError?.(err);
    } finally {
        inflight = false;
        lastDone = Date.now();
        if (!withTasks && tasksWanted()) {
            // Somebody began to want the tasks while this read was out: they don't wait for the next change.
            again = false;
            void read();
        } else if (again) {
            again = false;
            readAfterBurst();
        }
    }
}

function readWhenDue(): void {
    timer = null;
    if (inflight) {
        again = true;
        return;
    }
    const early = lastDone + (attentionPeriod(COUNTS_MIN_GAP_MS) ?? COUNTS_MIN_GAP_MS) - Date.now();
    if (early > 0) {
        timer = setTimeout(readWhenDue, early);
        return;
    }
    void read();
}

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
    const wait = Math.max(COUNTS_BURST_MS, lastDone + (attentionPeriod(COUNTS_MIN_GAP_MS) ?? COUNTS_MIN_GAP_MS) - now);
    timer = setTimeout(readWhenDue, wait);
}

function pollTurn(): void {
    const period = attentionPeriod(pollEvery);
    if (period === null) {
        stale = true;
        return;
    }
    if (Date.now() - lastStart >= period - 50) void read();
}

function setPoll(): void {
    const every = Math.min(...[...followers].map((f) => f.pollMs ?? DEFAULT_POLL_MS));
    if (every === pollEvery) return;
    pollEvery = every;
    if (poll) clearInterval(poll);
    poll = Number.isFinite(every) ? setInterval(pollTurn, every) : null;
}

function onAttentionChange(next: string): void {
    if (next === "away") {
        if (timer) stale = true;
        if (timer) clearTimeout(timer);
        timer = null;
    } else if (stale) {
        stale = false;
        void readWhenDue();
    }
}

/** Start receiving Needs-you counts; stop by calling the returned function. */
export function followCounts(follower: CountsFollower): () => void {
    followers.add(follower);
    if (!unsub) unsub = onMuxEvent(WpsEvent.WorkQueueChanged, readAfterBurst);
    if (!unwatch) unwatch = onAttention(onAttentionChange);
    setPoll();
    if (latest) follower.onCounts(latest, latestTasks);
    if (follower.wantsTasks && !latestTasks) {
        // The person opened the panel: read now, not after the gap between reads.
        void read();
    } else if (latest && attentionLevel() === "away") {
        stale = true;
    } else if (!inflight && (!latest || Date.now() - lastDone >= COUNTS_MIN_GAP_MS)) {
        void read();
    }
    return () => {
        followers.delete(follower);
        setPoll();
        if (follower.wantsTasks && !tasksWanted()) {
            latestTasks = null;
            signature = "";
        }
        if (followers.size > 0) return;
        unsub?.();
        unsub = null;
        unwatch?.();
        unwatch = null;
        if (timer) clearTimeout(timer);
        timer = null;
        if (poll) clearInterval(poll);
        poll = null;
        pollEvery = 0;
        stale = false;
    };
}

/** For tests: forget all counts followers and the last answer. */
export function resetCountsFollowing(): void {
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
    latestTasks = null;
    signature = "";
}
