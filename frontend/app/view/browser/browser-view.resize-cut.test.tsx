// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A browser page is cut away behind its picture while the window is resized, as it is for an in-app drag: for
 * the length of a long frame the page is not where its pane is, and would be drawn outside its chrome. It is held
 * where it was for as long as the window is resized, and gets its final rect once the window has been still.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { beginDrag, endDrag } from "@/app/drag/drag-session";
import { RESIZE_QUIET_MS } from "@/app/platform/window-resize-state";
import { pageCutAway } from "./browser-view";

beforeEach(() => {
    vi.useFakeTimers();
});
afterEach(() => {
    vi.advanceTimersByTime(RESIZE_QUIET_MS * 2);
    endDrag("cancel");
    vi.useRealTimers();
});

describe("when a browser page is cut away", () => {
    it("is not while nothing moves", () => {
        expect(pageCutAway()).toBe(false);
    });

    it("is for every step of a window resize, and ends once the window has been still", () => {
        window.dispatchEvent(new Event("resize"));
        expect(pageCutAway()).toBe(true);
        for (let i = 0; i < 20; i++) {
            vi.advanceTimersByTime(16);
            window.dispatchEvent(new Event("resize"));
            expect(pageCutAway(), `frame ${i} of the resize`).toBe(true);
        }
        vi.advanceTimersByTime(RESIZE_QUIET_MS);
        expect(pageCutAway()).toBe(false);
    });

    it("is still for an element drag, as before", () => {
        beginDrag("tile");
        expect(pageCutAway()).toBe(true);
        endDrag("drop");
        expect(pageCutAway()).toBe(false);
    });
});
