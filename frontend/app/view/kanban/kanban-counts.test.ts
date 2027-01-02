// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    list: vi.fn(),
    handlers: new Set<() => void>(),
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

import {
    COUNTS_BURST_MS,
    COUNTS_MIN_GAP_MS,
    followCounts,
    needsByBoardFromCounts,
    needsCountFromCounts,
    resetCountsFollowing,
} from "./kanban-counts";

const settle = () => vi.advanceTimersByTimeAsync(0);

describe("the counts-only follower and Needs-you arithmetic", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        h.list.mockReset();
        h.handlers.clear();
        h.watchers.clear();
        h.level = "active";
    });
    afterEach(() => {
        resetCountsFollowing();
        vi.useRealTimers();
    });

    it("matches needsCountOf plus episodes for regular needs and covered unavailable holders", () => {
        const counts = {
            needs_by_board: { main: 1, work: 2 },
            unavailable: [
                { block_id: "b2", uid: "u2", claimed_by_uid: "u2", counts: { main: 2 }, count: 2 },
                { block_id: "b3", uid: "u3", claimed_by_uid: "u3", counts: { main: 1, work: 1 }, count: 2 },
            ],
        };
        expect(needsByBoardFromCounts(counts)).toEqual({ main: 4, work: 3 });
        expect(needsCountFromCounts(counts)).toBe(7);
        const episodes = [{ block_ids: ["b2"], agent_ids: [] }];
        expect(needsByBoardFromCounts(counts, episodes)).toEqual({ main: 2, work: 3 });
        expect(needsCountFromCounts(counts, episodes)).toBe(1 + 2 + 3);
        const byUid = [{ block_ids: [], agent_ids: ["u3"] }];
        expect(needsByBoardFromCounts(counts, byUid)).toEqual({ main: 3, work: 2 });
        expect(needsCountFromCounts(counts, byUid)).toBe(1 + 3 + 2);
    });

    it("asks for counts_only and shares one request across followers", async () => {
        h.list.mockResolvedValue({ counts: { needs_by_board: { main: 2 }, unavailable: [] }, now: 0 });
        const a: number[] = [];
        const b: number[] = [];
        const stopA = followCounts({ onCounts: (c) => a.push(needsCountFromCounts(c)), pollMs: 30_000 });
        const stopB = followCounts({ onCounts: (c) => b.push(needsCountFromCounts(c)) });
        await settle();
        expect(h.list).toHaveBeenCalledTimes(1);
        expect(h.list).toHaveBeenCalledWith({}, { board: "all", counts_only: true });
        expect(a).toEqual([2]);
        expect(b).toEqual([2]);
        stopA();
        stopB();
        expect(h.handlers.size).toBe(0);
    });

    it("skips an identical counts answer and reads again on a change burst", async () => {
        h.list.mockResolvedValue({ counts: { needs_by_board: { main: 2 }, unavailable: [] }, now: 0 });
        const seen: number[] = [];
        const stop = followCounts({ onCounts: (c) => seen.push(needsCountFromCounts(c)), pollMs: 30_000 });
        await settle();
        expect(seen).toEqual([2]);
        await vi.advanceTimersByTimeAsync(1_000);
        h.list.mockResolvedValue({ counts: { needs_by_board: { main: 2 }, unavailable: [] }, now: 1 });
        h.handlers.forEach((fn) => fn());
        await vi.advanceTimersByTimeAsync(COUNTS_BURST_MS + 10);
        await settle();
        expect(seen).toEqual([2]);
        h.handlers.forEach((fn) => fn());
        await vi.advanceTimersByTimeAsync(1_100);
        h.list.mockResolvedValue({ counts: { needs_by_board: { main: 3 }, unavailable: [] }, now: 2 });
        h.handlers.forEach((fn) => fn());
        await vi.advanceTimersByTimeAsync(COUNTS_BURST_MS + COUNTS_MIN_GAP_MS + 10);
        await settle();
        expect(seen.at(-1)).toBe(3);
        stop();
    });

    const answer = (n: number, tasks?: unknown[]) => ({ counts: { needs_by_board: { main: n }, unavailable: [] }, ...(tasks ? { tasks } : {}), now: 0 });

    it("asks for the tasks only while somebody wants them, and at once, not after the gap between reads", async () => {
        h.list.mockImplementation((_c: unknown, data: { needs_tasks?: boolean }) =>
            Promise.resolve(answer(1, data.needs_tasks ? [{ id: "w1", v: "a" }] : undefined))
        );
        const badge = followCounts({ onCounts: () => {} });
        await settle();
        expect(h.list).toHaveBeenLastCalledWith({}, { board: "all", counts_only: true });
        const seen: unknown[] = [];
        const panel = followCounts({ wantsTasks: true, onCounts: (_c, tasks) => seen.push(tasks) });
        await settle();
        expect(h.list).toHaveBeenLastCalledWith({}, { board: "all", counts_only: true, needs_tasks: true });
        expect(seen.at(-1)).toEqual([{ id: "w1", v: "a" }]);
        panel();
        await vi.advanceTimersByTimeAsync(COUNTS_MIN_GAP_MS);
        h.handlers.forEach((fn) => fn());
        await vi.advanceTimersByTimeAsync(COUNTS_BURST_MS + 10);
        expect(h.list).toHaveBeenLastCalledWith({}, { board: "all", counts_only: true });
        badge();
    });

    it("tells of a task that changed while the number stayed", async () => {
        h.list.mockResolvedValue(answer(1, [{ id: "w1", v: "a" }]));
        const seen: unknown[] = [];
        const stop = followCounts({ wantsTasks: true, onCounts: (_c, tasks) => seen.push(tasks?.[0]?.v) });
        await settle();
        await vi.advanceTimersByTimeAsync(COUNTS_MIN_GAP_MS);
        h.list.mockResolvedValue(answer(1, [{ id: "w1", v: "b" }]));
        h.handlers.forEach((fn) => fn());
        await vi.advanceTimersByTimeAsync(COUNTS_BURST_MS + 10);
        expect(seen).toEqual(["a", "b"]);
        stop();
    });

    it("sends no tasks from a srv that only counts, and says when a read failed", async () => {
        h.list.mockResolvedValue(answer(2));
        const seen: unknown[] = [];
        const failed = vi.fn();
        const stop = followCounts({ wantsTasks: true, onCounts: (_c, tasks) => seen.push(tasks), onError: failed });
        await settle();
        expect(seen).toEqual([null]);
        expect(h.list).toHaveBeenCalledTimes(1);
        await vi.advanceTimersByTimeAsync(COUNTS_MIN_GAP_MS);
        h.list.mockRejectedValue(new Error("gone"));
        h.handlers.forEach((fn) => fn());
        await vi.advanceTimersByTimeAsync(COUNTS_BURST_MS + 10);
        expect(failed).toHaveBeenCalled();
        stop();
    });
});
