// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RESIZE_QUIET_MS, windowResizing } from "./window-resize-state";

beforeEach(() => {
    vi.useFakeTimers();
});
afterEach(() => {
    vi.advanceTimersByTime(RESIZE_QUIET_MS * 2);
    vi.useRealTimers();
});

describe("windowResizing", () => {
    it("is false until the window is resized, true from the first event, false once it has been quiet", () => {
        expect(windowResizing()).toBe(false);
        window.dispatchEvent(new Event("resize"));
        expect(windowResizing()).toBe(true);
        vi.advanceTimersByTime(RESIZE_QUIET_MS - 1);
        expect(windowResizing()).toBe(true);
        vi.advanceTimersByTime(1);
        expect(windowResizing()).toBe(false);
    });

    it("stays true through a run of events, each one restarting the quiet time", () => {
        window.dispatchEvent(new Event("resize"));
        for (let i = 0; i < 10; i++) {
            vi.advanceTimersByTime(RESIZE_QUIET_MS - 20);
            window.dispatchEvent(new Event("resize"));
            expect(windowResizing()).toBe(true);
        }
        vi.advanceTimersByTime(RESIZE_QUIET_MS);
        expect(windowResizing()).toBe(false);
    });
});
