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

import { BURST_MS, MIN_GAP_MS, followBoard, readBoardNow, resetBoardFollowing } from "./kanban-follow";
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

    it("reads now for a move of the operator's, without waiting for a burst", async () => {
        const stop = followBoard({ onBoard: () => {} });
        await settle();
        h.list.mockClear();
        void readBoardNow();
        await settle();
        expect(h.list).toHaveBeenCalledTimes(1);
        stop();
    });
});
