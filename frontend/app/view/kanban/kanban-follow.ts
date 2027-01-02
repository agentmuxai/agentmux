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
//
// A poll's or a change's read also waits while the person types (`typing-pace.ts`): applying a board takes the UI
// thread. The person's own moves (`readBoardNow`) do not wait.

import { attentionLevel, attentionPeriod, onAttention } from "@/app/attention/attention";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { afterTypingPause } from "@/app/view/agent/typing-pace";
import { createSignal } from "solid-js";

import { publishBoardTasks } from "./kanban-links";
import type { KanbanAgent, KanbanBoard, KanbanTask } from "./kanban-types";

/** Wait this long for the rest of a burst of changes before reading the board. */
export const BURST_MS = 300;
/** The least time between two reads caused by changes, however fast the fleet moves tasks. */
export const MIN_GAP_MS = 1_000;
/** A burst of changes that never pauses is read after this long. */
const MAX_BURST_MS = 2_000;

interface BoardFollower {
    /** The board, every board's tasks, as srv answered. */
    onBoard: (board: KanbanBoard) => void;
    /** A read failed. The next change, poll or `readBoardNow` tries again. */
    onError?: (err: unknown) => void;
    /** Also read this often while following, for changes that raise no event here (another AgentMux's agents). */
    pollMs?: number;
    /** This follower only reads the small link/palette fields: srv answers `index_only` when every follower does. */
    index?: boolean;
    /** A read answered, whether or not anything moved: for what the board's rows don't carry (epics). */
    onRead?: () => void;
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
/** Whether `latest` holds full task rows; an `index_only` answer cannot be handed to a full-board follower. */
let latestIsIndex = false;
/** Whether the read in flight is an `index_only` one; a full follower joining it needs a full read after it. */
let readingIndex = false;
let forceNext = false;
let unwatch: (() => void) | null = null;
/** A change or a poll came while nobody could see the board: it is read once when the window is seen again. */
let stale = false;
/** Cancels the read that waits for a pause in the person's typing. */
let held: (() => void) | null = null;
/** A read failed and the followers were told: the next one that succeeds hands them the board, moved or not. */
let failed = false;
/** Whether older finished tasks remain to page in (from the full list or the last page). */
const [finishedMore, setFinishedMore] = createSignal(false);
let loadingOlder = false;
/** Reads wait for a page in flight, and a page waits for a read in flight, so neither overwrites the other's board. */
const loadWaiters: (() => void)[] = [];
const readWaiters: (() => void)[] = [];

const FINISHED_WINDOW_MS = 7 * 24 * 60 * 60 * 1000;
const isFinishedState = (state: string): boolean => state === "done" || state === "cancelled" || state === "failed";

/** A read found the held board unmoved: nothing to say, unless the followers still show that the last one failed. */
function unmoved(previous: KanbanBoard, answer: KanbanBoard): void {
    latest = { ...previous, stamp: answer.stamp ?? previous.stamp, now: answer.now ?? previous.now };
    for (const f of [...followers]) f.onRead?.();
    if (!failed) return;
    failed = false;
    // The small rows of an index read never reach a follower of the full board.
    for (const f of [...followers]) if (!latestIsIndex || f.index === true) f.onBoard(latest);
}

/** The agents by `key`, keeping the first of two with the same one (one agent in two panes), as srv's holder_of does. */
function firstBy(agents: readonly KanbanAgent[], key: (a: KanbanAgent) => string | null | undefined): Map<string, KanbanAgent> {
    const out = new Map<string, KanbanAgent>();
    for (const a of agents) {
        const k = key(a);
        if (k && !out.has(k)) out.set(k, a);
    }
    return out;
}

/** Merge an incremental or older-finished-page answer into the board already held. `stamp` is kept on a page so a
 *  concurrent change is not skipped. */
export function mergeBoard(prev: KanbanBoard, delta: KanbanBoard): KanbanBoard {
    if (!delta.partial) return delta;
    const names = delta.names ?? prev.names;
    const withNames = (t: KanbanTask): KanbanTask => {
        if (!names) return t;
        let out = t;
        let changed = false;
        const claimed = t.claimed_by_uid ? names[t.claimed_by_uid] : undefined;
        if (claimed != null && claimed !== out.claimed_by_name) {
            out = { ...out, claimed_by_name: claimed };
            changed = true;
        }
        const target = t.target_agent_uid ? names[t.target_agent_uid] : undefined;
        if (target != null && target !== out.target_agent_name) {
            out = { ...out, target_agent_name: target };
            changed = true;
        }
        if (!changed) return t;
        // The server version hashes the old names; drop it so KanbanModel.keepUnchanged does not swap the old
        // task object (with the old names) back in.
        const { v: _v, ...fresh } = out;
        return fresh;
    };
    // Every answer carries the live agents list, so an agent going out of quota (or working again) refreshes its
    // holders' tasks even though the claimed rows themselves are unchanged and no longer resent on every delta.
    const agentKey = (a: KanbanAgent | null | undefined): string =>
        a
            ? `${a.block_id}|${a.name}|${a.display ?? ""}|${a.uid ?? ""}|${a.state}|${a.color ?? ""}|${a.quiet_since_ms ?? ""}|${a.unavailable ? JSON.stringify(a.unavailable) : ""}`
            : "";
    const agentByUid = delta.agents ? firstBy(delta.agents, (a) => a.uid) : null;
    const agentByName = delta.agents ? firstBy(delta.agents, (a) => a.name) : null;
    // Resolve the holder the way srv's holder_of does (uid when the task has one, else agent id), so a returned
    // agent or a new block id for the same agent is picked up even when the claimed row itself is not resent.
    const findHolder = (t: KanbanTask): KanbanAgent | null => {
        if (!agentByUid || !agentByName) return t.holder ?? null;
        if (t.claimed_by_uid) return agentByUid.get(t.claimed_by_uid) ?? null;
        if (t.claimed_by) return agentByName.get(t.claimed_by) ?? null;
        return null;
    };
    const withHolder = (t: KanbanTask): KanbanTask => {
        if (!agentByUid || !agentByName || (!t.claimed_by && !t.claimed_by_uid)) return t;
        const next = findHolder(t);
        const unavailableChanged =
            JSON.stringify(t.holder_unavailable ?? null) !== JSON.stringify(next?.unavailable ?? null);
        if (agentKey(t.holder) === agentKey(next) && !unavailableChanged) return t;
        const { v: _v, ...rest } = t;
        return { ...rest, holder: next, holder_unavailable: next?.unavailable ?? null };
    };
    const byId = new Map(prev.tasks.map((t) => [t.id, t]));
    for (const t of delta.tasks ?? []) {
        const old = byId.get(t.id);
        if (!old || !t.v || !old.v || old.v !== t.v) byId.set(t.id, withNames(t));
    }
    const tasks: KanbanTask[] = [...byId.values()]
        .map((t) => withHolder(withNames(t)))
        .sort((a, b) => b.updated_at - a.updated_at);
    const { partial: _partial, page: _page, ...rest } = delta;
    return {
        ...rest,
        tasks,
        names,
        agent_colors: { ...(prev.agent_colors ?? {}), ...(delta.agent_colors ?? {}) },
        stamp: delta.page === "finished" ? prev.stamp : delta.stamp,
        finished_more: delta.finished_more ?? prev.finished_more,
    };
}

/** A reply with this many changed rows (or over a board this large) is applied in pieces across frames. */
const YIELD_TASKS = 64;
const yieldToMain = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

/** First-field order in JSON can differ between Rust map builds; compare with keys sorted. */
function canonical(v: unknown): string {
    if (Array.isArray(v)) return `[${v.map(canonical).join(",")}]`;
    if (v && typeof v === "object") {
        const o = v as Record<string, unknown>;
        return `{${Object.keys(o)
            .sort()
            .map((k) => `${JSON.stringify(k)}:${canonical(o[k])}`)
            .join(",")}}`;
    }
    return JSON.stringify(v);
}

function sameMeta(prev: KanbanBoard, delta: KanbanBoard): boolean {
    if (canonical(prev.agents ?? null) !== canonical(delta.agents ?? null)) return false;
    if (canonical(prev.boards ?? null) !== canonical(delta.boards ?? null)) return false;
    if (canonical(prev.default_board ?? null) !== canonical(delta.default_board ?? null)) return false;
    // A delta only carries names/colours for agents it knows and rows it sent; mergeBoard keeps the rest.
    for (const [uid, name] of Object.entries(delta.names ?? {})) {
        if ((prev.names?.[uid] ?? null) !== name) return false;
    }
    for (const [uid, color] of Object.entries(delta.agent_colors ?? {})) {
        if ((prev.agent_colors?.[uid] ?? null) !== color) return false;
    }
    // mergeBoard keeps the previous value when a delta sends no finished_more.
    if (delta.finished_more != null && (prev.finished_more ?? null) !== delta.finished_more) return false;
    return true;
}

/**
 * Whether every row of a delta is one already held, by its version. A delta always carries the newest row again (its
 * stamp is that row's time), so "no rows" alone never happens on a board with a task on it.
 */
function sameRows(prev: KanbanBoard, delta: KanbanBoard): boolean {
    const rows = delta.tasks ?? [];
    if (rows.length === 0) return true;
    const versions = new Map(prev.tasks.map((t) => [t.id, t.v]));
    return rows.every((t) => t.v !== undefined && versions.get(t.id) === t.v);
}

function boardWantsIndex(): boolean {
    return followers.size > 0 && [...followers].every((f) => f.index === true);
}

function listRequest(index: boolean, since: number) {
    return {
        board: "all",
        ...(since > 0 ? { since } : {}),
        ...(index ? { index_only: true } : {}),
    };
}

/** How many of the held tasks the server's list counts at `answer`'s time: every unfinished one, and the finished
 *  ones of its window up to its limit, which is on those alone. */
function listedCount(held: KanbanBoard, answer: KanbanBoard): number {
    const cutoff = answer.now - FINISHED_WINDOW_MS;
    const open = held.tasks.filter((t) => !isFinishedState(t.state)).length;
    const recent = held.tasks.filter((t) => isFinishedState(t.state) && t.updated_at >= cutoff).length;
    return open + (answer.task_limit != null ? Math.min(recent, answer.task_limit) : recent);
}

async function read(turn = Date.now()): Promise<void> {
    if (inflight) {
        again = true;
        return;
    }
    inflight = true;
    lastStart = turn;
    const index = boardWantsIndex();
    readingIndex = index;
    try {
        // A page in flight finishes first, so this read starts from a board that includes it.
        while (loadingOlder) await new Promise<void>((resolve) => loadWaiters.push(resolve));
        const requestPrevious = latest;
        // A full follower cannot be handed an index-only board: it gets one fresh full read instead of a delta.
        const since = requestPrevious && !(index === false && latestIsIndex) ? requestPrevious.stamp ?? 0 : 0;
        let answer = await RpcApi.KanbanListCommand(TabRpcClient, listRequest(index, since));
        let finalIndex = index;
        const previous = latest;
        if (previous && answer.partial && answer.page == null && sameRows(previous, answer) && sameMeta(previous, answer)) {
            // Nothing moved (the server still answers the metadata and the live count): don't rebuild, publish or
            // rerender any follower for it. A count mismatch still takes the resync path below.
            if (answer.task_total == null) return unmoved(previous, answer);
            if (listedCount(previous, answer) === answer.task_total) return unmoved(previous, answer);
        }
        let heavy = (answer.tasks?.length ?? 0) > YIELD_TASKS || ((previous?.tasks.length ?? 0) > 500 && answer.partial === true);
        if (heavy) await yieldToMain();
        // Pages wait for this read, so the current board still includes everything it held when the read began.
        const base = latest;
        let board = base && answer.partial ? mergeBoard(base, answer) : answer;
        // A delta cannot name a purged task: compare only the tasks in the server's live window (open, or finished
        // within the 7-day window), so paged-in older finished rows never look like a deletion.
        if (base && answer.partial && answer.page == null && answer.task_total != null) {
            if (listedCount(board, answer) !== answer.task_total) {
                answer = await RpcApi.KanbanListCommand(TabRpcClient, listRequest(index, 0));
                finalIndex = index;
                heavy = (answer.tasks?.length ?? 0) > YIELD_TASKS;
                if (heavy) await yieldToMain();
                board = answer;
            }
        }
        if (heavy) await yieldToMain();
        setFinishedMore(board.finished_more === true);
        publishBoardTasks(board);
        latest = board;
        latestIsIndex = finalIndex;
        failed = false;
        if (heavy) await yieldToMain();
        for (const f of [...followers]) {
            if (!followers.has(f)) continue;
            // A full follower that joined during an index read waits for the full read below, never the small rows.
            if (finalIndex && f.index !== true) continue;
            f.onBoard(board);
            f.onRead?.();
            if (heavy) await yieldToMain();
        }
    } catch (err) {
        failed = true;
        for (const f of [...followers]) {
            if (readingIndex && f.index !== true) continue;
            f.onError?.(err);
        }
    } finally {
        inflight = false;
        readingIndex = false;
        lastDone = Date.now();
        if (again) {
            again = false;
            if (forceNext) {
                forceNext = false;
                if (attentionLevel() === "away") stale = true;
                else void read();
            } else {
                readAfterBurst();
            }
        }
        for (const wake of readWaiters.splice(0)) wake();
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
    readWhenQuiet();
}

/** Read for a poll or a change, at once or at the person's next pause. */
function readWhenQuiet(): void {
    if (held) return;
    // The read's turn is now, however long it then waits for a pause: the poll's next turn is counted from here.
    const asked = Date.now();
    held = afterTypingPause(() => {
        held = null;
        if (followers.size === 0) return;
        if (attentionLevel() === "away") stale = true;
        else void read(asked);
    });
}

function dropHeld(): void {
    held?.();
    held = null;
}

/** Read now, for the operator's own move or a view that was just shown; a read already running reads once more after. */
export function readBoardNow(): Promise<void> {
    if (timer) clearTimeout(timer);
    timer = null;
    dropHeld();
    return read();
}

/** Whether older finished tasks can be paged in (the full list excluded them, or a page has more). */
export const hasOlderFinished = finishedMore;

/** Ask for the next page of finished tasks older than the oldest one held. Keeps the revision so the next incremental
 *  read still sees changes that happened while the page was on its way. */
export async function loadOlderFinished(limit = 50): Promise<void> {
    if (!latest || loadingOlder) return;
    // A read in flight finishes first: the page then merges into a board that already has its delta, and the next
    // read (waiting for this page) starts from the board the page leaves behind.
    while (inflight) await new Promise<void>((resolve) => readWaiters.push(resolve));
    if (!latest || loadingOlder) return;
    const finished = latest.tasks.filter((t) => isFinishedState(t.state));
    // Page order is (updated_at DESC, id DESC): the cursor is the lowest such pair held, so tasks sharing a
    // millisecond are still paged exactly once.
    const oldest = finished.reduce<KanbanTask | null>((min, t) => {
        if (!min) return t;
        if (t.updated_at !== min.updated_at) return t.updated_at < min.updated_at ? t : min;
        return t.id < min.id ? t : min;
    }, null);
    const before = oldest ? oldest.updated_at : latest.now - 7 * 24 * 60 * 60 * 1000;
    loadingOlder = true;
    try {
        const answer = await RpcApi.KanbanListCommand(TabRpcClient, {
            board: "all",
            finished_before: before,
            finished_limit: limit,
            ...(oldest ? { finished_before_id: oldest.id } : {}),
        });
        if (!latest) return;
        const board = answer.partial ? mergeBoard(latest, answer) : answer;
        latest = board;
        setFinishedMore(answer.finished_more === true);
        publishBoardTasks(board);
        for (const f of [...followers]) f.onBoard(board);
    } catch (err) {
        failed = true;
        for (const f of [...followers]) f.onError?.(err);
    } finally {
        loadingOlder = false;
        for (const wake of loadWaiters.splice(0)) wake();
    }
}

/** A poll's turn: skipped while the window is away, and while it is only watched unless that many times the period has passed. */
function pollTurn(): void {
    const period = attentionPeriod(pollEvery);
    if (period === null) {
        stale = true;
        return;
    }
    if (Date.now() - lastStart >= period - 50) readWhenQuiet();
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
        if (timer || held) stale = true;
        if (timer) clearTimeout(timer);
        timer = null;
        dropHeld();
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
    const full = follower.index !== true;
    const needsFull = full && latestIsIndex;
    if (latest && !needsFull) follower.onBoard(latest);
    if (latest && attentionLevel() === "away") {
        // Nobody can see it yet: what was read is handed over, and the next look reads again.
        stale = true;
    } else if (!inflight && (needsFull || !latest || Date.now() - lastDone >= MIN_GAP_MS)) {
        // A read already running reaches this follower too.
        void readBoardNow();
    } else if (full && inflight && readingIndex) {
        // The index read in flight will skip this follower; read full right after it.
        forceNext = true;
        again = true;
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
        dropHeld();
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
    dropHeld();
    failed = false;
    pollEvery = 0;
    inflight = again = stale = false;
    lastDone = lastStart = burstStart = 0;
    latest = null;
    latestIsIndex = false;
    readingIndex = false;
    forceNext = false;
    loadingOlder = false;
    for (const wake of [...loadWaiters.splice(0), ...readWaiters.splice(0)]) wake();
    setFinishedMore(false);
}
