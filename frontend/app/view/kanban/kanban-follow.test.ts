// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One follower of the task queue for every view (SPEC_KANBAN_PERFORMANCE_2026_12_13.md, section 1, step 2): a burst of
 * changes is one read, however many views follow; nothing is subscribed or polled while nobody does.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    list: vi.fn(),
    handlers: new Set<() => void>(),
    publish: vi.fn(),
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

describe("the one follower of the board", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        h.list.mockReset();
        h.publish.mockReset();
        h.handlers.clear();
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
