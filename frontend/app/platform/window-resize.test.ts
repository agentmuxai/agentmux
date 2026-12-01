// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * window-resize.ts — the "window is being resized" signal that lets hidden
 * window tabs skip layout during a resize, and the idle drain that lets them
 * catch up afterwards (ANALYSIS_WINDOW_RESIZE_REPAINT_LAG_2026_10_06.md).
 */

import { afterEach, describe, expect, it, vi } from "vitest";
import { setChromeZoomSignal } from "@/app/store/chrome-zoom";
import {
    drainWhenIdle,
    installWindowResizeTracking,
    layoutBehind,
    markLayoutBehind,
    noteSplitterDrag,
    noteWindowResize,
    resetWindowResizeForTests,
    WINDOW_RESIZE_SETTLE_MS,
    windowResizing,
} from "./window-resize";

afterEach(() => {
    resetWindowResizeForTests();
    vi.useRealTimers();
});

describe("windowResizing", () => {
    it("is on from the first resize until the window settles", () => {
        vi.useFakeTimers();
        expect(windowResizing()).toBe(false);
        noteWindowResize();
        expect(windowResizing()).toBe(true);
        vi.advanceTimersByTime(WINDOW_RESIZE_SETTLE_MS - 1);
        expect(windowResizing()).toBe(true);
        vi.advanceTimersByTime(1);
        expect(windowResizing()).toBe(false);
    });

    it("stays on through a drag: each step pushes the settle point back", () => {
        vi.useFakeTimers();
        for (let i = 0; i < 10; i++) {
            noteWindowResize();
            vi.advanceTimersByTime(16);
        }
        expect(windowResizing()).toBe(true);
        vi.advanceTimersByTime(WINDOW_RESIZE_SETTLE_MS);
        expect(windowResizing()).toBe(false);
    });

    it("follows the window's resize events once installed, and installs once", () => {
        vi.useFakeTimers();
        const add = vi.spyOn(window, "addEventListener");
        installWindowResizeTracking(window);
        installWindowResizeTracking(window);
        expect(add.mock.calls.filter(([type]) => type === "resize")).toHaveLength(1);
        window.dispatchEvent(new Event("resize"));
        expect(windowResizing()).toBe(true);
        add.mockRestore();
    });
});

describe("drainWhenIdle", () => {
    it("runs one step per idle period until a step returns false", () => {
        vi.useFakeTimers();
        vi.stubGlobal("requestIdleCallback", undefined);
        let left = 3;
        const step = vi.fn(() => --left > 0);
        drainWhenIdle(step);
        expect(step).not.toHaveBeenCalled();
        vi.advanceTimersByTime(16);
        expect(step).toHaveBeenCalledTimes(1);
        vi.advanceTimersByTime(100);
        expect(step).toHaveBeenCalledTimes(3);
        vi.unstubAllGlobals();
    });

    it("stops when cancelled", () => {
        vi.useFakeTimers();
        vi.stubGlobal("requestIdleCallback", undefined);
        const step = vi.fn(() => true);
        const cancel = drainWhenIdle(step);
        vi.advanceTimersByTime(16);
        cancel();
        vi.advanceTimersByTime(200);
        expect(step).toHaveBeenCalledTimes(1);
        vi.unstubAllGlobals();
    });
});

describe("layoutBehind", () => {
    it("holds a pane that skipped layout until the window settles, then releases one per idle period", () => {
        vi.useFakeTimers();
        vi.stubGlobal("requestIdleCallback", undefined);
        noteWindowResize();
        for (const id of ["a", "b", "c"]) markLayoutBehind(id);
        expect(["a", "b", "c"].map(layoutBehind)).toEqual([true, true, true]);
        vi.advanceTimersByTime(WINDOW_RESIZE_SETTLE_MS - 1);
        expect(["a", "b", "c"].map(layoutBehind)).toEqual([true, true, true]);
        vi.advanceTimersByTime(1);
        expect(windowResizing()).toBe(false);
        // the first idle period after the settle releases the first pane only
        vi.advanceTimersByTime(16);
        expect(["a", "b", "c"].map(layoutBehind)).toEqual([false, true, true]);
        vi.advanceTimersByTime(16);
        expect(["a", "b", "c"].map(layoutBehind)).toEqual([false, false, true]);
        vi.advanceTimersByTime(16);
        expect(["a", "b", "c"].map(layoutBehind)).toEqual([false, false, false]);
        vi.unstubAllGlobals();
    });

    it("stops releasing when the window is resized again, and picks up at the next settle", () => {
        vi.useFakeTimers();
        vi.stubGlobal("requestIdleCallback", undefined);
        noteWindowResize();
        markLayoutBehind("a");
        markLayoutBehind("b");
        vi.advanceTimersByTime(WINDOW_RESIZE_SETTLE_MS + 16);
        expect(layoutBehind("a")).toBe(false);
        noteWindowResize();
        vi.advanceTimersByTime(100);
        expect(layoutBehind("b")).toBe(true);
        vi.advanceTimersByTime(WINDOW_RESIZE_SETTLE_MS + 16);
        expect(layoutBehind("b")).toBe(false);
        vi.unstubAllGlobals();
    });
});

describe("a splitter drag during the catch-up", () => {
    const behind = (ids: string[]) => ids.map(layoutBehind);

    it("pauses the drain and keeps the queue, then releases one per idle period after the drag ends", () => {
        vi.useFakeTimers();
        vi.stubGlobal("requestIdleCallback", undefined);
        noteWindowResize();
        for (const id of ["a", "b", "c", "d"]) markLayoutBehind(id);
        vi.advanceTimersByTime(WINDOW_RESIZE_SETTLE_MS + 16);
        expect(behind(["a", "b", "c", "d"])).toEqual([false, true, true, true]);
        noteSplitterDrag(true);
        vi.advanceTimersByTime(500);
        expect(behind(["a", "b", "c", "d"])).toEqual([false, true, true, true]);
        noteSplitterDrag(false);
        vi.advanceTimersByTime(16);
        expect(behind(["a", "b", "c", "d"])).toEqual([false, false, true, true]);
        vi.advanceTimersByTime(16);
        expect(behind(["a", "b", "c", "d"])).toEqual([false, false, false, true]);
        vi.unstubAllGlobals();
    });

    it("keeps the queue when the window's resize settles while the drag goes on", () => {
        vi.useFakeTimers();
        vi.stubGlobal("requestIdleCallback", undefined);
        noteSplitterDrag(true);
        noteWindowResize();
        for (const id of ["a", "b", "c"]) markLayoutBehind(id);
        vi.advanceTimersByTime(WINDOW_RESIZE_SETTLE_MS + 200);
        expect(windowResizing()).toBe(false);
        expect(behind(["a", "b", "c"])).toEqual([true, true, true]);
        noteSplitterDrag(false);
        vi.advanceTimersByTime(16);
        expect(behind(["a", "b", "c"])).toEqual([false, true, true]);
        vi.unstubAllGlobals();
    });

    it("waits for the last of two overlapping drags", () => {
        vi.useFakeTimers();
        vi.stubGlobal("requestIdleCallback", undefined);
        markLayoutBehind("a");
        noteSplitterDrag(true);
        noteSplitterDrag(true);
        noteSplitterDrag(false);
        vi.advanceTimersByTime(200);
        expect(layoutBehind("a")).toBe(true);
        noteSplitterDrag(false);
        vi.advanceTimersByTime(16);
        expect(layoutBehind("a")).toBe(false);
        vi.unstubAllGlobals();
    });

    it("ignores an end with no drag counted", () => {
        vi.useFakeTimers();
        vi.stubGlobal("requestIdleCallback", undefined);
        markLayoutBehind("a");
        noteSplitterDrag(false);
        noteSplitterDrag(true);
        vi.advanceTimersByTime(200);
        expect(layoutBehind("a")).toBe(true);
        vi.unstubAllGlobals();
    });
});

describe("a chrome zoom step", () => {
    it("counts as a resize, so hidden window tabs skip layout until the steps stop", () => {
        vi.useFakeTimers();
        installWindowResizeTracking();
        expect(windowResizing()).toBe(false);
        setChromeZoomSignal(1.2);
        expect(windowResizing()).toBe(true);
        vi.advanceTimersByTime(WINDOW_RESIZE_SETTLE_MS);
        expect(windowResizing()).toBe(false);
        setChromeZoomSignal(1);
    });
});
