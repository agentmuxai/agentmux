// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { KEPT_AT_MOST_MS, keepTabInFront, tabKeptInFront } from "./tab-kept-in-front";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
    vi.runAllTimers();
    vi.useRealTimers();
});

describe("a tab kept in front while the next one gets ready", () => {
    it("is kept for its own pane until it is let go", () => {
        const stop = keepTabInFront("p1", "a");
        expect([tabKeptInFront("p1"), tabKeptInFront("p2")]).toEqual(["a", undefined]);
        stop();
        expect(tabKeptInFront("p1")).toBeUndefined();
    });

    it("is let go after a while when nobody says so", () => {
        keepTabInFront("p1", "a");
        vi.advanceTimersByTime(KEPT_AT_MOST_MS - 1);
        expect(tabKeptInFront("p1")).toBe("a");
        vi.advanceTimersByTime(1);
        expect(tabKeptInFront("p1")).toBeUndefined();
    });

    it("stays while a later switch of the same pane still waits, whatever the earlier one does", () => {
        const first = keepTabInFront("p1", "a");
        vi.advanceTimersByTime(KEPT_AT_MOST_MS - 100);
        const second = keepTabInFront("p1", "b");
        first();
        vi.advanceTimersByTime(200);
        expect(tabKeptInFront("p1")).toBe("b");
        second();
        expect(tabKeptInFront("p1")).toBeUndefined();
    });
});
