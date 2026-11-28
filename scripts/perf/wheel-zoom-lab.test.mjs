// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";
import { summarizeWheel, tableOf } from "./wheel-zoom-lab.mjs";

const frame = (start, duration, blocking, scripts) => ({ start, duration, blocking, scripts });

describe("summarizeWheel", () => {
    const raw = {
        supported: true,
        loaf: [
            frame(100, 90, 40, [
                { invoker: "Window.onwheel", type: "event-listener", duration: 30, forced: 28 },
                { invoker: "DOMWebSocket.onmessage", type: "event-listener", duration: 20, forced: 2 },
            ]),
            frame(400, 60, 10, [{ invoker: "FrameRequestCallback", type: "user-callback", duration: 12, forced: 0 }]),
        ],
        frames: [0, 16, 32, 120, 136],
    };

    it("adds the long frames, their scripts and their forced layout, and picks out the wheel listeners", () => {
        expect(summarizeWheel(raw)).toEqual({
            supported: true,
            longFrames: 2,
            longFrameMs: 150,
            blockingMs: 50,
            scriptMs: 62,
            forcedMs: 30,
            wheelListeners: 1,
            wheelListenerMs: 30,
            wheelForcedMs: 28,
            worstFrameMs: 88,
        });
    });

    it("says so when the page reports no long animation frames, and copes with an empty read", () => {
        expect(summarizeWheel({ loaf: [], frames: [], supported: false }).supported).toBe(false);
        expect(summarizeWheel({})).toMatchObject({ longFrames: 0, longFrameMs: 0, worstFrameMs: null });
    });
});

describe("tableOf", () => {
    it("takes the median of the runs, per variant and case", () => {
        const run = (forcedMs) => ({ wheel: { longFrames: 1, longFrameMs: 50, blockingMs: 10, scriptMs: 20, forcedMs, wheelListeners: 2, wheelListenerMs: 8, wheelForcedMs: forcedMs, worstFrameMs: 70 } });
        const rows = tableOf({ before: { idle: [run(30), run(10), run(20)] } });
        expect(rows).toHaveLength(1);
        expect(rows[0]).toMatchObject({ variant: "before", case: "idle", runs: 3, forcedMs: 20, wheelForcedMs: 20 });
    });
});
