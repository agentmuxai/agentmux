// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import { afterIdle, IDLE_TIMEOUT_MS } from "./idle";

afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

describe("afterIdle", () => {
    it("uses requestIdleCallback with the timeout, and its cancel cancels the idle callback", () => {
        const calls: Array<{ cb: () => void; options?: IdleRequestOptions }> = [];
        const cancels: number[] = [];
        vi.stubGlobal("requestIdleCallback", (cb: IdleRequestCallback, options?: IdleRequestOptions) => {
            calls.push({ cb: () => cb({ didTimeout: false, timeRemaining: () => 50 } as IdleDeadline), options });
            return 7;
        });
        vi.stubGlobal("cancelIdleCallback", (id: number) => cancels.push(id));
        let ran = 0;
        const cancel = afterIdle(() => ran++);
        expect(calls).toHaveLength(1);
        expect(calls[0].options).toEqual({ timeout: IDLE_TIMEOUT_MS });
        cancel();
        expect(cancels).toEqual([7]);
        calls[0].cb();
        expect(ran).toBe(1);
    });

    it("falls back to a task when the browser has no requestIdleCallback, and cancel clears it", () => {
        vi.useFakeTimers();
        vi.stubGlobal("requestIdleCallback", undefined);
        let ran = 0;
        afterIdle(() => ran++);
        const cancel = afterIdle(() => ran++);
        cancel();
        vi.advanceTimersByTime(0);
        expect(ran).toBe(1);
    });
});
