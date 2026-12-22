// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the dreams item counts: the dreams being run or checked, the countdowns that run and the first to end;
// and how the time left on it reads. Reads again on the two events, and a burst of events is one or two reads.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    list: vi.fn(),
    retire: vi.fn(),
    handlers: {} as Record<string, () => void>,
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { DreamsListCommand: (...a: unknown[]) => h.list(...a), AgentRetireCommand: (...a: unknown[]) => h.retire(...a) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (name: string, fn: () => void) => {
        h.handlers[name] = fn;
        return () => {};
    },
}));

import { dreamsPulse, pulseOf, pulseShown, startDreamsPulse, timeLeft } from "./dreams-pulse";

const HOUR = 3_600_000;

describe("pulseOf", () => {
    it("counts the dreams being run or checked, and not the ones waiting or done", () => {
        const dreams = ["queued", "running", "checking", "held", "ready", "applied", "failed"].map((state) => ({ state }));
        expect(pulseOf(dreams, []).running).toBe(2);
    });

    it("counts the countdowns and names when the first ends", () => {
        const p = pulseOf([], [{ ends_at_ms: 9 * HOUR }, { ends_at_ms: 3 * HOUR }]);
        expect(p).toEqual({ running: 0, retiring: 2, endsAtMs: 3 * HOUR });
    });

    it("is not shown when nothing runs and nothing counts down", () => {
        expect(pulseShown(pulseOf([{ state: "applied" }], []))).toBe(false);
        expect(pulseShown(pulseOf([{ state: "running" }], []))).toBe(true);
        expect(pulseShown(pulseOf([], [{ ends_at_ms: 1 }]))).toBe(true);
    });
});

describe("timeLeft", () => {
    it("reads whole hours, rounded up, from an hour on", () => {
        expect(timeLeft(20 * HOUR, 0)).toEqual({ unit: "hours", n: 20 });
        expect(timeLeft(19 * HOUR + 1, 0)).toEqual({ unit: "hours", n: 20 });
        expect(timeLeft(HOUR, 0)).toEqual({ unit: "hours", n: 1 });
    });

    it("reads minutes under an hour, and never less than one", () => {
        expect(timeLeft(35 * 60_000, 0)).toEqual({ unit: "minutes", n: 35 });
        expect(timeLeft(10, 0)).toEqual({ unit: "minutes", n: 1 });
        expect(timeLeft(0, 5 * HOUR)).toEqual({ unit: "minutes", n: 1 });
    });
});

describe("the reads", () => {
    beforeEach(() => {
        h.list.mockReset();
        h.retire.mockReset();
        h.list.mockResolvedValue({ dreams: [{ state: "running" }] });
        h.retire.mockResolvedValue({ answer: { retiring: [{ ends_at_ms: 5 * HOUR }], retired: [] } });
    });
    afterEach(() => vi.restoreAllMocks());

    it("reads once at the start, and again on each of the two events", async () => {
        startDreamsPulse();
        await vi.waitFor(() => expect(dreamsPulse()).toEqual({ running: 1, retiring: 1, endsAtMs: 5 * HOUR }));
        expect(h.list).toHaveBeenCalledTimes(1);
        expect(h.list).toHaveBeenCalledWith({}, { limit: 50 });
        expect(h.retire).toHaveBeenCalledWith({}, { step: "retired" });

        h.list.mockResolvedValue({ dreams: [] });
        h.handlers["dreams:changed"]();
        await vi.waitFor(() => expect(dreamsPulse().running).toBe(0));

        h.retire.mockResolvedValue({ answer: { retiring: [], retired: [] } });
        h.handlers["agents:changed"]();
        await vi.waitFor(() => expect(dreamsPulse().retiring).toBe(0));
    });

    it("makes one more read, not one per event, for a burst that arrives while one runs", async () => {
        let release!: () => void;
        h.list.mockImplementation(() => new Promise((res) => (release = () => res({ dreams: [] }))));
        h.handlers["dreams:changed"]();
        await vi.waitFor(() => expect(h.list).toHaveBeenCalledTimes(1));
        h.handlers["dreams:changed"]();
        h.handlers["agents:changed"]();
        h.handlers["dreams:changed"]();
        h.list.mockResolvedValue({ dreams: [] });
        release();
        await vi.waitFor(() => expect(h.list).toHaveBeenCalledTimes(2));
        await new Promise((r) => setTimeout(r, 20));
        expect(h.list).toHaveBeenCalledTimes(2);
    });

    it("keeps what it last read when a read fails", async () => {
        h.list.mockResolvedValue({ dreams: [{ state: "running" }] });
        h.handlers["dreams:changed"]();
        await vi.waitFor(() => expect(dreamsPulse().running).toBe(1));
        h.list.mockRejectedValue(new Error("down"));
        h.handlers["dreams:changed"]();
        await new Promise((r) => setTimeout(r, 20));
        expect(dreamsPulse().running).toBe(1);
    });
});
