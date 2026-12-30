// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One follower of the task queue for every view (SPEC_KANBAN_PERFORMANCE_2026_12_13.md, section 1, steps 2 and 4): a burst
 * of changes is one read, however many views follow; nothing is subscribed or polled while nobody does; and nothing is
 * read while the window is away.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    list: vi.fn(),
    handlers: new Set<() => void>(),
    publish: vi.fn(),
    level: "active" as "active" | "watching" | "away",
    watchers: new Set<(next: string, prev: string) => void>(),
}));

vi.mock("@/app/attention/attention", () => ({
    attentionLevel: () => h.level,
    attentionPeriod: (ms: number) => (h.level === "away" ? null : h.level === "watching" ? ms * 4 : ms),
    onAttention: (fn: (next: string, prev: string) => void) => {
        h.watchers.add(fn);
        return () => h.watchers.delete(fn);
    },
}));

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { KanbanListCommand: h.list } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_event: string, fn: () => void) => {
        h.handlers.add(fn);
        return () => h.handlers.delete(fn);
    },
}));
vi.mock("./kanban-links", () => ({ publishBoardTasks: h.publish }));

import { BURST_MS, MIN_GAP_MS, followBoard, hasOlderFinished, loadOlderFinished, mergeBoard, readBoardNow, resetBoardFollowing } from "./kanban-follow";
import { keepUnchanged } from "./kanban-model";
import type { KanbanBoard } from "./kanban-types";

const board = (n: number) => ({ tasks: [], agents: [], marker: n }) as unknown as KanbanBoard;
const change = () => h.handlers.forEach((fn) => fn());
/** Let the awaited read settle. */
const settle = () => vi.advanceTimersByTimeAsync(0);
const look = (next: "active" | "watching" | "away") => {
    const prev = h.level;
    h.level = next;
    h.watchers.forEach((fn) => fn(next, prev));
};

describe("the one follower of the board", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        h.list.mockReset();
        h.publish.mockReset();
        h.handlers.clear();
        h.watchers.clear();
        h.level = "active";
        let n = 0;
        h.list.mockImplementation(() => Promise.resolve(board(++n)));
    });
    afterEach(() => {
        resetBoardFollowing();
        vi.useRealTimers();
    });

    it("reads once for any number of views, and hands each the same answer", async () => {
        const seen: KanbanBoard[][] = [[], [], []];
        const stops = seen.map((into) => followBoard({ onBoard: (b) => into.push(b) }));
        await settle();
        expect(h.list).toHaveBeenCalledTimes(1);
        expect(h.list).toHaveBeenCalledWith({}, { board: "all" });
        expect(h.publish).toHaveBeenCalledTimes(1);
        expect(h.handlers.size).toBe(1);
        expect(seen[0]).toHaveLength(1);
        expect(seen[1][0]).toBe(seen[0][0]);
        expect(seen[2][0]).toBe(seen[0][0]);
        stops.forEach((stop) => stop());
    });

    it("reads once for a burst of changes, after the burst", async () => {
        const stop = followBoard({ onBoard: () => {} });
        await settle();
        h.list.mockClear();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        for (let i = 0; i < 5; i++) {
            change();
            await vi.advanceTimersByTimeAsync(BURST_MS / 3);
        }
        expect(h.list).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(BURST_MS);
        expect(h.list).toHaveBeenCalledTimes(1);
        stop();
    });

    it("reads a burst that never pauses after two seconds, so a busy fleet cannot starve the board", async () => {
        const stop = followBoard({ onBoard: () => {} });
        await settle();
        h.list.mockClear();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        for (let i = 0; i < 30; i++) {
            change();
            await vi.advanceTimersByTimeAsync(100);
        }
        expect(h.list.mock.calls.length).toBeGreaterThanOrEqual(1);
        stop();
    });

    it("reads at most once a second however often the queue changes", async () => {
        const stop = followBoard({ onBoard: () => {} });
        await settle();
        h.list.mockClear();
        for (let i = 0; i < 30; i++) {
            change();
            await vi.advanceTimersByTimeAsync(400);
        }
        // Twelve seconds of changes every 400 ms.
        expect(h.list.mock.calls.length).toBeLessThanOrEqual(12);
        expect(h.list.mock.calls.length).toBeGreaterThan(0);
        stop();
    });

    it("hands a view that joins the board already read, and reads again only when it is a second old", async () => {
        const first = followBoard({ onBoard: () => {} });
        await settle();
        h.list.mockClear();
        const joined: KanbanBoard[] = [];
        const second = followBoard({ onBoard: (b) => joined.push(b) });
        expect(joined).toHaveLength(1);
        await settle();
        expect(h.list).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        const late: KanbanBoard[] = [];
        const third = followBoard({ onBoard: (b) => late.push(b) });
        await settle();
        expect(h.list).toHaveBeenCalledTimes(1);
        expect(late).toHaveLength(2);
        [first, second, third].forEach((stop) => stop());
    });

    it("subscribes and polls only while somebody follows, at the quickest poll asked for", async () => {
        const slow = followBoard({ onBoard: () => {}, pollMs: 30_000 });
        const quick = followBoard({ onBoard: () => {}, pollMs: 15_000 });
        await settle();
        h.list.mockClear();
        await vi.advanceTimersByTimeAsync(15_000);
        expect(h.list).toHaveBeenCalledTimes(1);
        quick();
        h.list.mockClear();
        await vi.advanceTimersByTimeAsync(15_000);
        expect(h.list).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(15_000);
        expect(h.list).toHaveBeenCalledTimes(1);
        slow();
        expect(h.handlers.size).toBe(0);
        h.list.mockClear();
        change();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(h.list).not.toHaveBeenCalled();
    });

    it("keeps a second between the start of reads even when changes arrive while a slow read runs", async () => {
        const starts: number[] = [];
        h.list.mockImplementation(async () => {
            starts.push(Date.now());
            await new Promise((r) => setTimeout(r, 500));
            return board(starts.length);
        });
        const stop = followBoard({ onBoard: () => {} });
        await vi.advanceTimersByTimeAsync(1_000);
        starts.length = 0;
        for (let i = 0; i < 40; i++) {
            change();
            await vi.advanceTimersByTimeAsync(250);
        }
        expect(starts.length).toBeGreaterThan(2);
        starts.slice(1).forEach((t, i) => expect(t - starts[i]).toBeGreaterThanOrEqual(MIN_GAP_MS));
        stop();
    });

    it("polls on every turn while active, however long a read takes", async () => {
        h.list.mockImplementation(async () => {
            await new Promise((r) => setTimeout(r, 300));
            return board(1);
        });
        const stop = followBoard({ onBoard: () => {}, pollMs: 15_000 });
        await vi.advanceTimersByTimeAsync(1_000);
        h.list.mockClear();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(h.list).toHaveBeenCalledTimes(4);
        stop();
    });

    it("polls every fourth turn while only watched, however long a read takes", async () => {
        h.list.mockImplementation(async () => {
            await new Promise((r) => setTimeout(r, 300));
            return board(1);
        });
        const stop = followBoard({ onBoard: () => {}, pollMs: 15_000 });
        await vi.advanceTimersByTimeAsync(1_000);
        look("watching");
        h.list.mockClear();
        await vi.advanceTimersByTimeAsync(180_000);
        expect(h.list).toHaveBeenCalledTimes(3);
        stop();
    });

    it("reads nothing while the window is away, and once when it comes back", async () => {
        const stop = followBoard({ onBoard: () => {}, pollMs: 15_000 });
        await settle();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        h.list.mockClear();
        look("away");
        for (let i = 0; i < 10; i++) {
            change();
            await vi.advanceTimersByTimeAsync(5_000);
        }
        expect(h.list).not.toHaveBeenCalled();
        look("active");
        await settle();
        expect(h.list).toHaveBeenCalledTimes(1);
        look("watching");
        look("active");
        await settle();
        expect(h.list).toHaveBeenCalledTimes(1);
        stop();
    });

    it("drops a read already waiting when the window goes away, and reads it on the way back", async () => {
        const stop = followBoard({ onBoard: () => {} });
        await settle();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        h.list.mockClear();
        change();
        look("away");
        await vi.advanceTimersByTimeAsync(5_000);
        expect(h.list).not.toHaveBeenCalled();
        look("watching");
        await settle();
        expect(h.list).toHaveBeenCalledTimes(1);
        stop();
    });

    it("reads a quarter as often while the window is only watched", async () => {
        const stop = followBoard({ onBoard: () => {} });
        await settle();
        look("watching");
        h.list.mockClear();
        for (let i = 0; i < 30; i++) {
            change();
            await vi.advanceTimersByTimeAsync(400);
        }
        // Twelve seconds of changes: a read every four seconds at most.
        expect(h.list.mock.calls.length).toBeGreaterThan(0);
        expect(h.list.mock.calls.length).toBeLessThanOrEqual(3);
        stop();
    });

    it("hands a view that joins an away window the board it has, and does not read for it", async () => {
        const first = followBoard({ onBoard: () => {} });
        await settle();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        h.list.mockClear();
        look("away");
        const joined: KanbanBoard[] = [];
        const second = followBoard({ onBoard: (b) => joined.push(b) });
        await settle();
        expect(joined).toHaveLength(1);
        expect(h.list).not.toHaveBeenCalled();
        [first, second].forEach((stop) => stop());
        expect(h.watchers.size).toBe(0);
    });

    it("tells every view when a read fails, and reads again at the next change", async () => {
        h.list.mockRejectedValueOnce(new Error("no srv"));
        const errors: unknown[] = [];
        const boards: KanbanBoard[] = [];
        const stop = followBoard({ onBoard: (b) => boards.push(b), onError: (e) => errors.push(e) });
        await settle();
        expect(errors).toHaveLength(1);
        expect(boards).toHaveLength(0);
        change();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        expect(boards).toHaveLength(1);
        stop();
    });

    it("takes a failed read's error away at the next read that succeeds, though nothing moved", async () => {
        const first = {
            tasks: [{ id: "a", title: "A", state: "open", updated_at: 10, v: "1" }],
            agents: [], stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        // As srv answers a delta: the newest row again.
        const same = { ...first, now: 110, partial: true, task_total: 1, task_limit: 10 } as unknown as KanbanBoard;
        h.list.mockResolvedValueOnce(first).mockRejectedValueOnce(new Error("srv restarting")).mockResolvedValue(same);
        let error: unknown = null;
        const boards: KanbanBoard[] = [];
        const stop = followBoard({
            onBoard: (b) => {
                boards.push(b);
                error = null;
            },
            onError: (e) => (error = e),
        });
        await settle();
        const again = async () => {
            await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
            await readBoardNow();
        };
        await again();
        expect(error).not.toBeNull();
        await again();
        expect(error).toBeNull();
        expect(boards).toHaveLength(2);
        await again(); // unmoved once more: nobody is told
        expect(boards).toHaveLength(2);
        stop();
    });

    it("reads now for a move of the operator's, without waiting for a burst", async () => {
        const stop = followBoard({ onBoard: () => {} });
        await settle();
        h.list.mockClear();
        void readBoardNow();
        await settle();
        expect(h.list).toHaveBeenCalledTimes(1);
        stop();
    });

    it("asks only for changes since the stamp after the first full read, and merges them", async () => {
        const first = {
            tasks: [{ id: "a", title: "A", state: "open", updated_at: 10, v: "1" }, { id: "b", title: "B", state: "open", updated_at: 9, v: "1" }],
            agents: [], stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        const delta = {
            tasks: [{ id: "a", title: "A2", state: "open", updated_at: 20, v: "2" }],
            agents: [], stamp: 20, now: 200, partial: true, finished_more: null, task_total: 2,
        } as unknown as KanbanBoard;
        h.list.mockResolvedValueOnce(first).mockResolvedValueOnce(delta);
        const seen: KanbanBoard[] = [];
        const stop = followBoard({ onBoard: (b) => seen.push(b) });
        await settle();
        expect(h.list).toHaveBeenNthCalledWith(1, {}, { board: "all" });
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        change();
        await vi.advanceTimersByTimeAsync(BURST_MS + MIN_GAP_MS);
        await settle();
        expect(h.list).toHaveBeenNthCalledWith(2, {}, { board: "all", since: 10 });
        const merged = seen[seen.length - 1];
        expect(merged.stamp).toBe(20);
        expect(merged.tasks.map((t) => [t.id, t.title])).toEqual([["a", "A2"], ["b", "B"]]);
        expect(merged.partial).toBeUndefined();
        stop();
    });

    it("pages older finished tasks in, keeping the revision and the older-page flag", async () => {
        const full = {
            tasks: [{ id: "new", title: "New", state: "done", updated_at: 100, v: "1" }, { id: "open", title: "Open", state: "open", updated_at: 90, v: "1" }],
            agents: [], stamp: 100, now: 1000, finished_more: true,
        } as unknown as KanbanBoard;
        const page = {
            tasks: [{ id: "old", title: "Old", state: "done", updated_at: 50, v: "1" }],
            agents: [], stamp: 999, now: 1000, partial: true, page: "finished", finished_more: false,
        } as unknown as KanbanBoard;
        h.list.mockResolvedValueOnce(full).mockResolvedValueOnce(page);
        const seen: KanbanBoard[] = [];
        const stop = followBoard({ onBoard: (b) => seen.push(b) });
        await settle();
        expect(hasOlderFinished()).toBe(true);
        await loadOlderFinished(25);
        expect(h.list).toHaveBeenNthCalledWith(2, {}, {
            board: "all",
            finished_before: 100,
            finished_before_id: "new",
            finished_limit: 25,
        });
        const board = seen[seen.length - 1];
        expect(board.stamp).toBe(100);
        expect(board.tasks.map((t) => t.id).sort()).toEqual(["new", "old", "open"]);
        expect(board.finished_more).toBe(false);
        expect(hasOlderFinished()).toBe(false);
        stop();
    });

    it("resyncs with a full read when a delta's task_total shows a task was deleted", async () => {
        const first = {
            tasks: [{ id: "a", title: "A", state: "open", updated_at: 10, v: "1" }, { id: "b", title: "B", state: "open", updated_at: 9, v: "1" }],
            agents: [], stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        const delta = {
            tasks: [], agents: [], stamp: 20, now: 200, partial: true, finished_more: null, task_total: 1, task_limit: 2,
        } as unknown as KanbanBoard;
        const full = {
            tasks: [{ id: "a", title: "A", state: "open", updated_at: 10, v: "1" }],
            agents: [], stamp: 20, now: 200,
        } as unknown as KanbanBoard;
        h.list.mockResolvedValueOnce(first).mockResolvedValueOnce(delta).mockResolvedValueOnce(full);
        const seen: KanbanBoard[] = [];
        const stop = followBoard({ onBoard: (b) => seen.push(b) });
        await settle();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        change();
        await vi.advanceTimersByTimeAsync(BURST_MS + MIN_GAP_MS);
        await settle();
        expect(h.list).toHaveBeenNthCalledWith(2, {}, { board: "all", since: 10 });
        expect(h.list).toHaveBeenNthCalledWith(3, {}, { board: "all" });
        expect(seen[seen.length - 1].tasks.map((t) => t.id)).toEqual(["a"]);
        stop();
    });

    it("does not count unfinished tasks against the server's limit, which is on the finished ones", async () => {
        const full = {
            tasks: ["a", "b", "c"].map((id) => ({ id, title: id, state: "open", updated_at: 10, v: "1" })),
            agents: [], stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        const delta = {
            tasks: [], agents: [], stamp: 20, now: 200, partial: true, finished_more: null, task_total: 3, task_limit: 2,
        } as unknown as KanbanBoard;
        h.list.mockResolvedValueOnce(full).mockResolvedValueOnce(delta).mockResolvedValue(full);
        const onBoard = vi.fn();
        const stop = followBoard({ onBoard });
        await settle();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        change();
        await vi.advanceTimersByTimeAsync(BURST_MS + MIN_GAP_MS);
        await settle();
        expect(h.list).toHaveBeenCalledTimes(2);
        // Nothing moved: no view is told to draw the board again.
        expect(onBoard).toHaveBeenCalledTimes(1);
        stop();
    });

    it("does not treat paged-in older finished tasks as a deletion on the next delta", async () => {
        const now = 1_000_000_000_000;
        const full = {
            tasks: [{ id: "open", title: "Open", state: "open", updated_at: now - 10, v: "1" }],
            agents: [], stamp: 10, now, finished_more: true,
        } as unknown as KanbanBoard;
        const page = {
            tasks: [{ id: "old", title: "Old", state: "done", updated_at: 50, v: "1" }],
            agents: [], stamp: now, now, partial: true, page: "finished", finished_more: false,
        } as unknown as KanbanBoard;
        const delta = {
            tasks: [], agents: [], stamp: 20, now, partial: true, finished_more: null, task_total: 1,
        } as unknown as KanbanBoard;
        h.list.mockResolvedValueOnce(full).mockResolvedValueOnce(page).mockResolvedValueOnce(delta);
        const stop = followBoard({ onBoard: () => {} });
        await settle();
        await loadOlderFinished(25);
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        change();
        await vi.advanceTimersByTimeAsync(BURST_MS + MIN_GAP_MS);
        await settle();
        expect(h.list).toHaveBeenCalledTimes(3);
        expect(h.list).toHaveBeenNthCalledWith(3, {}, { board: "all", since: 10 });
        stop();
    });

    it("caps the held finished count at the server limit when checking for deletions", async () => {
        const first = {
            tasks: [
                { id: "a", title: "A", state: "done", updated_at: 10, v: "1" },
                { id: "b", title: "B", state: "done", updated_at: 9, v: "1" },
                { id: "c", title: "C", state: "done", updated_at: 8, v: "1" },
            ],
            agents: [], stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        const delta = {
            tasks: [], agents: [], stamp: 20, now: 200, partial: true, finished_more: null, task_total: 2, task_limit: 2,
        } as unknown as KanbanBoard;
        h.list.mockResolvedValueOnce(first).mockResolvedValueOnce(delta);
        const stop = followBoard({ onBoard: () => {} });
        await settle();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        change();
        await vi.advanceTimersByTimeAsync(BURST_MS + MIN_GAP_MS);
        await settle();
        expect(h.list).toHaveBeenCalledTimes(2);
        stop();
    });

    it("keeps the held board's agent colours and adds the delta's", () => {
        const prev = {
            tasks: [], agents: [], stamp: 10, now: 100, agent_colors: { u1: "#111" },
        } as unknown as KanbanBoard;
        const delta = {
            tasks: [], agents: [], stamp: 11, now: 110, partial: true, agent_colors: { u2: "#222" },
        } as unknown as KanbanBoard;
        expect(mergeBoard(prev, delta).agent_colors).toEqual({ u1: "#111", u2: "#222" });
    });

    it("updates an unchanged task's agent names from a delta's names map and survives keepUnchanged", () => {
        const prev = {
            tasks: [{ id: "a", title: "A", state: "open", updated_at: 10, v: "1", target_agent_uid: "u1", target_agent_name: "Old" }],
            agents: [], stamp: 10, now: 100, names: { u1: "Old" },
        } as unknown as KanbanBoard;
        const delta = { tasks: [], agents: [], stamp: 11, now: 110, partial: true, names: { u1: "New" } } as unknown as KanbanBoard;
        const merged = mergeBoard(prev, delta);
        expect(merged.tasks[0].target_agent_name).toBe("New");
        expect(merged.tasks[0].v).toBeUndefined();
        const kept = keepUnchanged(prev, merged);
        expect(kept.tasks[0].target_agent_name).toBe("New");
    });

    it("keeps an unchanged task object when merging a delta and replaces one with a new version", () => {
        const prev = board(1);
        prev.stamp = 5;
        prev.tasks = [
            { id: "a", title: "A", state: "open", updated_at: 5, v: "v1" },
            { id: "b", title: "B", state: "open", updated_at: 4, v: "v1" },
        ] as unknown as KanbanBoard["tasks"];
        const delta = {
            ...prev,
            partial: true,
            stamp: 6,
            tasks: [
                { id: "a", title: "A", state: "open", updated_at: 6, v: "v2" },
                { id: "b", title: "B", state: "open", updated_at: 4, v: "v1" },
            ],
        } as unknown as KanbanBoard;
        const merged = mergeBoard(prev, delta);
        expect(merged.tasks.find((t) => t.id === "a")?.v).toBe("v2");
        expect(merged.tasks.find((t) => t.id === "b")).toBe(prev.tasks[1]);
    });

    it("refreshes a holder's live state and unavailable reason from the delta's agents list without resending the row", () => {
        const prev = {
            tasks: [
                {
                    id: "c", title: "Claimed", state: "claimed", updated_at: 10, v: "old",
                    claimed_by_uid: "u1", holder: { name: "a", uid: "u1", block_id: "b1", state: "working" },
                    holder_unavailable: null, card: { num: 1 }, payload: "kept",
                },
            ],
            agents: [{ name: "a", uid: "u1", block_id: "b1", state: "working" }],
            stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        const delta = {
            tasks: [], agents: [{ name: "a", uid: "u1", block_id: "b1", state: "limited", unavailable: { resets_at_ms: 123 } }],
            stamp: 11, now: 110, partial: true, task_total: 1, task_limit: 10,
        } as unknown as KanbanBoard;
        const merged = mergeBoard(prev, delta);
        expect(merged.tasks[0].holder?.state).toBe("limited");
        expect(merged.tasks[0].holder_unavailable).toEqual({ resets_at_ms: 123 });
        expect(merged.tasks[0].payload).toBe("kept");
        expect(keepUnchanged(prev, merged).tasks[0]).toBe(merged.tasks[0]);
    });

    it("re-links a claimed task's holder by uid or name when the agent returns or gets a new block id", () => {
        const prev = {
            tasks: [
                {
                    id: "a", title: "Returned", state: "claimed", updated_at: 10, v: "v1",
                    claimed_by: "a", claimed_by_uid: "u1", holder: null, holder_unavailable: null, card: { num: 1 },
                },
                {
                    id: "b", title: "Restarted", state: "claimed", updated_at: 9, v: "v1",
                    claimed_by: "b", claimed_by_uid: "u2",
                    holder: { name: "b", uid: "u2", block_id: "old-b", state: "working" },
                    holder_unavailable: null, card: { num: 2 },
                },
                {
                    id: "c", title: "ByName", state: "claimed", updated_at: 8, v: "v1",
                    claimed_by: "c", claimed_by_uid: "", holder: null, holder_unavailable: null, card: { num: 3 },
                },
            ],
            agents: [], stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        const delta = {
            tasks: [],
            agents: [
                { name: "a", uid: "u1", block_id: "new-a", state: "working" },
                { name: "b", uid: "u2", block_id: "new-b", state: "idle" },
                { name: "c", uid: "u3", block_id: "new-c", state: "waiting" },
            ],
            stamp: 11, now: 110, partial: true, task_total: 3, task_limit: 10,
        } as unknown as KanbanBoard;
        const merged = mergeBoard(prev, delta);
        expect(merged.tasks.find((t) => t.id === "a")?.holder?.block_id).toBe("new-a");
        expect(merged.tasks.find((t) => t.id === "b")?.holder?.block_id).toBe("new-b");
        expect(merged.tasks.find((t) => t.id === "b")?.holder?.state).toBe("idle");
        expect(merged.tasks.find((t) => t.id === "c")?.holder?.block_id).toBe("new-c");
    });

    it("keeps the first of two registrations of one agent as its tasks' holder, as srv does", () => {
        const pane = (block_id: string, uid: string) => ({ name: "a", uid, block_id, state: "working" });
        const prev = {
            tasks: [
                { id: "u", v: "1", state: "claimed", updated_at: 2, claimed_by: "a", claimed_by_uid: "u1", holder: null, holder_unavailable: null, card: { num: 1 } },
                { id: "n", v: "1", state: "claimed", updated_at: 1, claimed_by: "a", claimed_by_uid: "", holder: null, holder_unavailable: null, card: { num: 2 } },
            ],
            agents: [],
        } as unknown as KanbanBoard;
        const delta = { partial: true, tasks: [], agents: [pane("first", "u1"), pane("second", "u1")] } as unknown as KanbanBoard;
        const merged = mergeBoard(prev, delta);
        expect(merged.tasks.map((t) => t.holder?.block_id)).toEqual(["first", "first"]);
        expect(mergeBoard(merged, delta).tasks[0]).toBe(merged.tasks[0]);
    });

    it("waits for a read in flight and keeps an older finished page loaded during it", async () => {
        const first = {
            tasks: [
                { id: "live", title: "Live", state: "open", updated_at: 10, v: "1" },
                { id: "new", title: "New", state: "done", updated_at: 9, v: "1" },
            ],
            agents: [], stamp: 10, now: 100, finished_more: true,
        } as unknown as KanbanBoard;
        const delta = {
            tasks: [{ id: "live", title: "Live2", state: "open", updated_at: 20, v: "2" }],
            agents: [], stamp: 20, now: 200, partial: true, task_total: 2, task_limit: 10,
        } as unknown as KanbanBoard;
        const page = {
            tasks: [{ id: "old", title: "Old", state: "done", updated_at: 1, v: "1" }],
            agents: [], stamp: 10, now: 200, partial: true, page: "finished", finished_more: false,
        } as unknown as KanbanBoard;
        let resolveDelta!: (b: KanbanBoard) => void;
        const deltaRead = new Promise<KanbanBoard>((resolve) => (resolveDelta = resolve));
        h.list.mockResolvedValueOnce(first).mockReturnValueOnce(deltaRead).mockResolvedValueOnce(page);
        const seen: KanbanBoard[] = [];
        const stop = followBoard({ onBoard: (b) => seen.push(b) });
        await settle();
        const readPromise = readBoardNow();
        expect(h.list).toHaveBeenCalledTimes(2);
        const pagePromise = loadOlderFinished(25);
        await settle();
        // The page waits for the delta read rather than racing ahead and being overwritten by it.
        expect(h.list).toHaveBeenCalledTimes(2);
        resolveDelta(delta);
        await settle();
        await readPromise;
        await pagePromise;
        expect(h.list).toHaveBeenNthCalledWith(3, {}, {
            board: "all", finished_before: 9, finished_before_id: "new", finished_limit: 25,
        });
        const final = seen[seen.length - 1];
        expect(final.tasks.map((t) => t.id).sort()).toEqual(["live", "new", "old"]);
        expect(final.tasks.find((t) => t.id === "live")?.title).toBe("Live2");
        expect(final.finished_more).toBe(false);
        stop();
    });

    it("does not rebuild or notify for a silent delta, then reads and delivers when something changes", async () => {
        const first = {
            tasks: [{ id: "a", title: "A", state: "open", updated_at: 10, v: "1" }],
            agents: [], boards: [{ id: "main", slug: "main", archived: false }], stamp: 10, now: 100,
            finished_more: true, names: { u1: "Ada", uExtra: "Other" }, agent_colors: { uExtra: "#fff" },
        } as unknown as KanbanBoard;
        const silent = {
            tasks: [], agents: [], boards: [{ id: "main", slug: "main", archived: false }],
            stamp: 10, now: 110, partial: true, task_total: 1, task_limit: 10,
            finished_more: null, names: { u1: "Ada" }, agent_colors: {},
        } as unknown as KanbanBoard;
        const changed = {
            tasks: [{ id: "a", title: "A2", state: "open", updated_at: 20, v: "2" }],
            agents: [], boards: [{ id: "main", slug: "main", archived: false }],
            stamp: 20, now: 200, partial: true, task_total: 1, task_limit: 10,
        } as unknown as KanbanBoard;
        h.list.mockResolvedValueOnce(first).mockResolvedValueOnce(silent).mockResolvedValueOnce(changed);
        const seen: KanbanBoard[] = [];
        const stop = followBoard({ onBoard: (b) => seen.push(b) });
        await settle();
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        change();
        await vi.advanceTimersByTimeAsync(BURST_MS + 10);
        await settle();
        expect(seen).toHaveLength(1);
        await vi.advanceTimersByTimeAsync(MIN_GAP_MS);
        change();
        await vi.advanceTimersByTimeAsync(BURST_MS + 10);
        await settle();
        expect(seen).toHaveLength(2);
        expect(seen[1].tasks[0].title).toBe("A2");
        stop();
    });

    it("gives a full follower that joins while an index read is in flight a full read after it", async () => {
        let resolveIndex!: (b: KanbanBoard) => void;
        const indexRead = new Promise<KanbanBoard>((resolve) => (resolveIndex = resolve));
        const indexBoard = {
            tasks: [{ id: "a", title: "A", state: "open", updated_at: 10, v: "1", card: { num: 1 } }],
            agents: [], stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        const fullBoard = {
            tasks: [{ id: "a", title: "A", state: "open", updated_at: 10, v: "1", payload: "full", card: { num: 1 } }],
            agents: [], stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        h.list.mockReturnValueOnce(indexRead).mockResolvedValueOnce(fullBoard);
        const indexSeen: KanbanBoard[] = [];
        const stopIndex = followBoard({ onBoard: (b) => indexSeen.push(b), index: true });
        const fullSeen: KanbanBoard[] = [];
        const stopFull = followBoard({ onBoard: (b) => fullSeen.push(b) });
        expect(fullSeen).toHaveLength(0);
        resolveIndex(indexBoard);
        await settle();
        expect(h.list).toHaveBeenNthCalledWith(1, {}, { board: "all", index_only: true });
        expect(h.list).toHaveBeenNthCalledWith(2, {}, { board: "all" });
        expect(fullSeen).toHaveLength(1);
        expect(fullSeen[0].tasks[0].payload).toBe("full");
        expect(indexSeen.every((b) => b.tasks[0].payload === undefined || b.tasks[0].payload === "full")).toBe(true);
        stopIndex();
        stopFull();
    });

    it("asks index_only when only index followers are mounted, and gives a later full follower a fresh full read", async () => {
        const indexBoard = {
            tasks: [{ id: "a", title: "A", state: "open", updated_at: 10, v: "1", card: { num: 1 } }],
            agents: [], stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        const fullBoard = {
            tasks: [{ id: "a", title: "A", state: "open", updated_at: 10, v: "1", payload: "full", card: { num: 1 } }],
            agents: [], stamp: 10, now: 100,
        } as unknown as KanbanBoard;
        h.list.mockResolvedValueOnce(indexBoard).mockResolvedValueOnce(fullBoard);
        const indexSeen: KanbanBoard[] = [];
        const stopIndex = followBoard({ onBoard: (b) => indexSeen.push(b), index: true });
        await settle();
        expect(h.list).toHaveBeenNthCalledWith(1, {}, { board: "all", index_only: true });
        const fullSeen: KanbanBoard[] = [];
        const stopFull = followBoard({ onBoard: (b) => fullSeen.push(b) });
        expect(fullSeen).toHaveLength(0);
        await settle();
        expect(h.list).toHaveBeenNthCalledWith(2, {}, { board: "all" });
        expect(fullSeen).toHaveLength(1);
        expect(fullSeen[0].tasks[0].payload).toBe("full");
        stopIndex();
        stopFull();
    });
});
