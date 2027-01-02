// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const lineCounts: Array<{ stream?: string; gen?: string; count: number } | "fail"> = [];
const countCalls: unknown[] = [];
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        BlockfileLineCountCommand: vi.fn(async (_c: unknown, data: unknown) => {
            countCalls.push(data);
            const next = lineCounts.shift();
            if (next === "fail") throw new Error("down");
            return next;
        }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

const reconnects: Array<() => void> = [];
vi.mock("@/app/store/domain-store", () => ({
    onReconnectRefresh: (refresh: () => void) => {
        reconnects.push(refresh);
        return () => void reconnects.splice(reconnects.indexOf(refresh), 1);
    },
}));

import type { AgentPaneModel } from "@/app/store/agent-pane-model";
import { catchUpOnReconnect, createToolOutputNoter, readTranscriptToEnd, startSharedZonePoll } from "./stream-side-channels";

beforeEach(() => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(new Date("2026-11-03T10:00:00Z"));
    lineCounts.length = 0;
    countCalls.length = 0;
});
afterEach(() => vi.useRealTimers());

describe("createToolOutputNoter", () => {
    const setup = () => {
        const dispatched: Array<Record<string, unknown>> = [];
        const model = { dispatchPane: (cmd: Record<string, unknown>) => dispatched.push(cmd) } as unknown as AgentPaneModel;
        return { dispatched, note: createToolOutputNoter(model) };
    };

    it("tells the reducer a call produced output, at most every 5 seconds per call", () => {
        const { dispatched, note } = setup();
        const now = Date.now();
        note("t1", "a");
        note("t1", "b");
        note("t2", "c");
        vi.advanceTimersByTime(4_999);
        note("t1", "d");
        expect(dispatched).toEqual([
            { type: "ToolOutput", id: "t1", at: now },
            { type: "ToolOutput", id: "t2", at: now },
        ]);
        vi.advanceTimersByTime(1);
        note("t1", "e");
        expect(dispatched.at(-1)).toEqual({ type: "ToolOutput", id: "t1", at: now + 5_000 });
        expect(dispatched).toHaveLength(3);
    });

    it("reports a known test runner's progress per call, once per change", () => {
        const { dispatched, note } = setup();
        note("t1", "running 4 tests\ntest a ... ok\n");
        note("t1", "test b ... ok\n");
        note("t2", "plain output\n");
        const progress = dispatched.filter((d) => d.type === "ToolProgress");
        expect(progress).toHaveLength(2);
        expect(progress.every((d) => d.id === "t1" && typeof d.text === "string")).toBe(true);
        expect(progress[0].text).not.toBe(progress[1].text);
    });
});

describe("startSharedZonePoll", () => {
    const cursorOn = (stream: string | null) => {
        const observed: unknown[][] = [];
        return {
            observed,
            cursor: {
                position: () => (stream === null ? null : { stream, gen: "g1", line: 0 }),
                observeCount: (...args: unknown[]) => void observed.push(args),
            } as never,
        };
    };
    const tick = async () => {
        await vi.advanceTimersByTimeAsync(5_000);
    };

    it("reports a count only once the next poll sees the same stream and generation, one poll late", async () => {
        const { cursor, observed } = cursorOn("g:agent");
        lineCounts.push({ stream: "g:agent", gen: "1", count: 10 }, { stream: "g:agent", gen: "1", count: 12 }, { stream: "g:agent", gen: "2", count: 3 });
        const stop = startSharedZonePoll("blk", "output", cursor);
        await tick();
        expect(observed).toEqual([]);
        await tick();
        expect(observed).toEqual([[10, "g:agent", "1"]]);
        await tick();
        expect(observed).toHaveLength(1); // the generation changed: nothing to compare with yet
        expect(countCalls[0]).toEqual({ block_id: "blk", filename: "output" });
        stop();
    });

    it("polls only a pane on a shared zone, and survives a failed read", async () => {
        const own = cursorOn("b:blk");
        const stopOwn = startSharedZonePoll("blk", "output", own.cursor);
        await tick();
        expect(countCalls).toHaveLength(0);
        stopOwn();

        const shared = cursorOn("g:agent");
        lineCounts.push("fail", { stream: "g:agent", gen: "1", count: 5 }, { stream: "g:agent", gen: "1", count: 6 });
        const stop = startSharedZonePoll("blk", "output", shared.cursor);
        await tick();
        await tick();
        await tick();
        expect(shared.observed).toEqual([[5, "g:agent", "1"]]);
        stop();
    });

    it("stops polling when stopped", async () => {
        const { cursor } = cursorOn("g:agent");
        const stop = startSharedZonePoll("blk", "output", cursor);
        stop();
        await tick();
        expect(countCalls).toHaveLength(0);
    });

    it("asks less often while the count stands still, and at the steady pace again once it moves", async () => {
        const { cursor } = cursorOn("g:agent");
        const same = { stream: "g:agent", gen: "1", count: 10 };
        lineCounts.push(same, same, same, same, same, { ...same, count: 11 }, { ...same, count: 12 });
        const stop = startSharedZonePoll("blk", "output", cursor);
        // The first answer is news; each unchanged one after it doubles the wait: 5 s, 5 s, 10 s, 20 s, 30 s.
        for (const [wait, calls] of [[5_000, 1], [5_000, 2], [10_000, 3], [20_000, 4], [30_000, 5]] as const) {
            await vi.advanceTimersByTimeAsync(wait - 1);
            expect(countCalls).toHaveLength(calls - 1);
            await vi.advanceTimersByTimeAsync(1);
            expect(countCalls).toHaveLength(calls);
        }
        // The count moved: the next ask is five seconds on, and so is the one after.
        await vi.advanceTimersByTimeAsync(30_000);
        expect(countCalls).toHaveLength(6);
        await tick();
        expect(countCalls).toHaveLength(7);
        stop();
    });

    it("keeps the pace it has while the pane is hidden or has no cursor", async () => {
        const { cursor } = cursorOn(null);
        const stop = startSharedZonePoll("blk", "output", cursor);
        await tick();
        await tick();
        expect(countCalls).toHaveLength(0);
        stop();
    });
});

describe("catchUpOnReconnect", () => {
    it("hands on what the inbox keeps once the count is read, before the cursor uses it", async () => {
        const order: string[] = [];
        let read: Promise<unknown> | undefined;
        lineCounts.push({ stream: "g:a", gen: "g1", count: 4 });
        const stop = catchUpOnReconnect("blk", "output", { catchUp: (r) => void (read = r().then(() => order.push("count used"))) }, () =>
            order.push("handed on")
        );
        reconnects.forEach((refresh) => refresh());
        await read;
        expect(order).toEqual(["handed on", "count used"]);
        stop();
        expect(reconnects).toEqual([]);
    });
});

describe("readTranscriptToEnd", () => {
    it("reads up to the end, waits a few seconds at most, and does nothing for a pane that is gone", async () => {
        let done = () => {};
        const catchUp = vi.fn(() => new Promise<void>((resolve) => (done = resolve)));
        const stop = catchUpOnReconnect("blk", "output", { catchUp }, () => {});
        let ended = 0;
        void readTranscriptToEnd("blk").then(() => ended++);
        await vi.advanceTimersByTimeAsync(100);
        expect(ended).toBe(0);
        done();
        await vi.advanceTimersByTimeAsync(0);
        expect(ended).toBe(1);
        void readTranscriptToEnd("blk").then(() => ended++);
        await vi.advanceTimersByTimeAsync(5_000);
        expect(ended).toBe(2);
        stop();
        await readTranscriptToEnd("blk");
        expect(catchUp).toHaveBeenCalledTimes(2);
    });
});
