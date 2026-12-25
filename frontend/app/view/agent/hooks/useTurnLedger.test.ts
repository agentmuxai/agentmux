// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot } from "solid-js";
import { describe, expect, it, vi } from "vitest";

const handlers: Array<(event: unknown) => void> = [];
vi.mock("@/app/store/mps", () => {
    const mock = {
        muxEventSubscribe: (sub: { handler: (event: unknown) => void }) => {
            handlers.push(sub.handler);
            return () => {};
        },
    };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        mock.muxEventSubscribe({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); } } as any);
    return { ...mock, onMuxEvent };
});

const recordTurn = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/token-usage", () => ({ recordTurn }));
vi.mock("@/app/store/mos", () => ({
    makeORef: (type: string, id: string) => `${type}:${id}`,
    getObjectValue: () => undefined,
}));

import { cachedTurnLedger, useTurnLedger } from "./useTurnLedger";

const payload = (turnId: number, passes: number) => ({
    data: { turn_id: turnId, started_at_ms: turnId, active: true, passes },
});

function mount(blockId: string) {
    const dispatched: Array<{ type: string; ledger?: { turnId: number; passes: number } }> = [];
    let dispose = () => {};
    createRoot((d) => {
        dispose = d;
        useTurnLedger(blockId, { dispatchPane: (c: any) => void dispatched.push(c) } as any);
    });
    return { dispatched, dispose };
}

describe("useTurnLedger", () => {
    it("re-feeds the latest ledger to a remounted pane, which gets no replay (#4492)", async () => {
        const first = mount("blk-remount");
        await Promise.resolve();
        handlers.at(-1)!(payload(500, 2));
        expect(first.dispatched.at(-1)?.ledger).toMatchObject({ turnId: 500, passes: 2 });
        first.dispose();

        const second = mount("blk-remount");
        await Promise.resolve();
        expect(second.dispatched[0]?.ledger).toMatchObject({ turnId: 500, passes: 2 });
        second.dispose();
    });

    it("adds what each report spends to the status bar's breakdown, once", async () => {
        recordTurn.mockClear();
        const m = mount("blk-cost");
        await Promise.resolve();
        const at = (seq: number, cost_usd: number) => ({ data: { turn_id: 700, started_at_ms: 700, active: true, seq, cost_usd } });
        handlers.at(-1)!(at(1, 0));
        handlers.at(-1)!(at(2, 0.25));
        handlers.at(-1)!(at(3, 0.25));
        expect(recordTurn.mock.calls).toEqual([["claude", null, { blockId: "blk-cost", agentName: "blk-cos", costUsd: 0.25, numTurns: 0 }]]);
        m.dispose();
    });

    it("keeps the newest turn when an older one arrives late", async () => {
        const m = mount("blk-order");
        await Promise.resolve();
        handlers.at(-1)!(payload(900, 1));
        handlers.at(-1)!(payload(800, 3));
        expect(cachedTurnLedger("blk-order")?.turnId).toBe(900);
        m.dispose();
    });
});
