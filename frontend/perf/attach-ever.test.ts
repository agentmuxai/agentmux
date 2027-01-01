// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import type { LongFrame } from "./long-frames";

let hear: ((frame: LongFrame) => void) | null = null;
vi.mock("./long-frames", async (orig) => ({
    ...(await orig<typeof import("./long-frames")>()),
    subscribeLongFrames: (l: (frame: LongFrame) => void) => {
        hear = l;
        return () => void (hear = null);
    },
}));

import { framesGroup, startFrameRecord } from "./attach";

const frame = (startTime: number, duration: number) => ({ startTime, duration, blockingDuration: duration, scripts: [] }) as unknown as LongFrame;

describe("the frames group's running total", () => {
    it("adds every long frame, keeps counting past the list's trim, and starts again at zero with a new record", () => {
        const stop = startFrameRecord();
        expect(framesGroup(10, []).ever_ms).toBe(0);
        hear?.(frame(1_000, 80));
        hear?.(frame(2_000, 120.5));
        // A frame six minutes later trims the first two from the list, and the total still holds them.
        hear?.(frame(1_000 + 6 * 60_000, 60));
        expect(framesGroup(1_000 + 6 * 60_000, []).ever_ms).toBe(260.5);
        stop?.();
        const again = startFrameRecord();
        expect(framesGroup(10, []).ever_ms).toBe(0);
        again?.();
    });

    it("covers only the time since the record began when that is under a minute", () => {
        const t0 = performance.now();
        const stop = startFrameRecord();
        const w = framesGroup(t0 + 5_000, []).window_ms;
        expect(w).toBeGreaterThan(4_000);
        expect(w).toBeLessThanOrEqual(5_000);
        stop?.();
    });
});
