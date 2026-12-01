// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, test, expect, beforeEach, afterEach, vi } from "vitest";
import {
    bouncingTabId,
    markTabLanded,
    computeInsertionPoint,
    insertionPointToIndex,
    tabWrapperRefs,
    startWindowTabDrag,
    releaseWindowTabDrag,
    endWindowTabDrag,
    draggedWindowTabId,
    decideTabRelease,
    TEAR_PAST_PX,
} from "./tabbar-dnd";
import { beginDrag, endDrag, session } from "@/app/drag/drag-session";
import { LANDING_BOUNCE_MS } from "@/app/element/pane-tab-landing";
import { setAnimationSettings } from "@/app/motion/motion";

// Tests use fake HTMLDivElements with mocked getBoundingClientRect.

function makeFakeEl(left: number, width: number): HTMLDivElement {
    const el = document.createElement("div");
    el.getBoundingClientRect = () => ({
        left,
        width,
        right: left + width,
        top: 0,
        bottom: 30,
        height: 30,
        x: left,
        y: 0,
        toJSON: () => {},
    });
    return el;
}

// ── computeInsertionPoint ─────────────────────────────────────────────────────
//
// The reorder rule. Thresholds
// on each remaining tab's CENTER, not the inter-tab gap: the dragged tab stays
// in the strip at opacity 0.35 but is EXCLUDED from the scan, so a gap-midpoint
// rule measured the cursor against the empty space it still occupied and landed
// the "cross to move" threshold ~1.5–2 tab-widths away. makeFakeEl(left, width)
// ⇒ a tab spanning [left, left+width], so center = left + width/2.

describe("computeInsertionPoint", () => {
    beforeEach(() => {
        tabWrapperRefs.clear();
        endDrag("cancel");
    });
    afterEach(() => {
        tabWrapperRefs.clear();
        endDrag("cancel");
    });

    test("returns null when no tabs are registered", () => {
        expect(computeInsertionPoint(100)).toBeNull();
    });

    test("returns null when only the dragged tab is registered", () => {
        tabWrapperRefs.set("tab-a", makeFakeEl(0, 100));
        startWindowTabDrag("tab-a", "ws-1", true);
        expect(computeInsertionPoint(50)).toBeNull();
    });

    test("cursor left of the first tab's center → insert before the first tab", () => {
        tabWrapperRefs.set("tab-a", makeFakeEl(0, 100));   // center 50
        tabWrapperRefs.set("tab-b", makeFakeEl(100, 100)); // center 150
        // 40 < 50 → before tab-a
        expect(computeInsertionPoint(40)).toEqual({ beforeTabId: null, afterTabId: "tab-a" });
    });

    test("cursor between two centers → lands in that gap", () => {
        tabWrapperRefs.set("tab-a", makeFakeEl(0, 100));   // center 50
        tabWrapperRefs.set("tab-b", makeFakeEl(100, 100)); // center 150
        tabWrapperRefs.set("tab-c", makeFakeEl(200, 100)); // center 250
        // 160: past 50 and 150, < 250 → between tab-b and tab-c
        expect(computeInsertionPoint(160)).toEqual({ beforeTabId: "tab-b", afterTabId: "tab-c" });
    });

    test("cursor past every center → append after the last tab", () => {
        tabWrapperRefs.set("tab-a", makeFakeEl(0, 100));   // center 50
        tabWrapperRefs.set("tab-b", makeFakeEl(100, 100)); // center 150
        expect(computeInsertionPoint(500)).toEqual({ beforeTabId: "tab-b", afterTabId: null });
    });

    test("exactly at a center goes to the next gap (clientX < center is exclusive)", () => {
        tabWrapperRefs.set("tab-a", makeFakeEl(0, 100));   // center 50
        tabWrapperRefs.set("tab-b", makeFakeEl(100, 100)); // center 150
        // 50 < 50 is false → move on; 50 < 150 → between tab-a and tab-b
        expect(computeInsertionPoint(50)).toEqual({ beforeTabId: "tab-a", afterTabId: "tab-b" });
    });

    test("crossing a neighbour's CENTER commits the move (regression: not the gap midpoint)", () => {
        // Drag tab-a (excluded from the scan). Remaining: tab-b(center150),
        // tab-c(center250). The move to after tab-b must commit as soon as the
        // cursor crosses tab-b's center (150) — NOT the tab-b/tab-c gap
        // midpoint (200), which was the old "too tight" behaviour.
        tabWrapperRefs.set("tab-a", makeFakeEl(0, 100));   // dragged, excluded
        tabWrapperRefs.set("tab-b", makeFakeEl(100, 100)); // center 150
        tabWrapperRefs.set("tab-c", makeFakeEl(200, 100)); // center 250
        startWindowTabDrag("tab-a", "ws-1", true);
        // just left of tab-b's center → before tab-b
        expect(computeInsertionPoint(149)).toEqual({ beforeTabId: null, afterTabId: "tab-b" });
        // just right of tab-b's center → after tab-b (well short of the gap midpoint)
        expect(computeInsertionPoint(151)).toEqual({ beforeTabId: "tab-b", afterTabId: "tab-c" });
    });

    test("scan order is left-to-right regardless of insertion order into the registry", () => {
        // Registry insertion order is reversed; computeInsertionPoint sorts by left.
        tabWrapperRefs.set("tab-c", makeFakeEl(200, 100)); // center 250
        tabWrapperRefs.set("tab-a", makeFakeEl(0, 100));   // center 50
        tabWrapperRefs.set("tab-b", makeFakeEl(100, 100)); // center 150
        expect(computeInsertionPoint(40)).toEqual({ beforeTabId: null, afterTabId: "tab-a" });
        expect(computeInsertionPoint(300)).toEqual({ beforeTabId: "tab-c", afterTabId: null });
    });
});

// ── insertionPointToIndex ─────────────────────────────────────────────────────
//
// Cross-window merge/remount index conversion: the incoming tab is NOT in
// `tabs`, so no removal-shift adjustment (SPEC_CROSS_WINDOW_TAB_REMOUNT §4.2).

describe("insertionPointToIndex", () => {
    const tabs = ["a", "b", "c"];

    test("null insertion point appends at end", () => {
        expect(insertionPointToIndex(null, tabs)).toBe(3);
        expect(insertionPointToIndex(null, [])).toBe(0);
    });

    test("before the first tab inserts at 0", () => {
        expect(insertionPointToIndex({ beforeTabId: null, afterTabId: "a" }, tabs)).toBe(0);
    });

    test("after the last tab appends at end", () => {
        expect(insertionPointToIndex({ beforeTabId: "c", afterTabId: null }, tabs)).toBe(3);
    });

    test("between two tabs inserts at the afterTabId position", () => {
        expect(insertionPointToIndex({ beforeTabId: "a", afterTabId: "b" }, tabs)).toBe(1);
        expect(insertionPointToIndex({ beforeTabId: "b", afterTabId: "c" }, tabs)).toBe(2);
    });

    test("unknown afterTabId falls back to append", () => {
        expect(insertionPointToIndex({ beforeTabId: "a", afterTabId: "ghost" }, tabs)).toBe(3);
    });
});

// ── decideTabRelease ──────────────────────────────────────────────────────────
//
// Strip: x 0-500, y 0-30. Tear-off needs a release more than TEAR_PAST_PX
// below it.

describe("decideTabRelease", () => {
    const strip = { left: 0, right: 500, top: 0, bottom: 30 };
    const ip = { beforeTabId: "tab-a", afterTabId: "tab-b" };
    const base = { escaped: false, ip, stripRect: strip, tabCount: 3, draggedTabId: "tab-c", canTearOff: true };
    const at = (clientX: number, clientY: number) => ({ clientX, clientY });

    test("a release inside the strip with an insertion point reorders", () => {
        expect(decideTabRelease({ ...base, input: at(200, 15) })).toBe("reorder");
    });

    test("inside the strip without an insertion point does nothing", () => {
        expect(decideTabRelease({ ...base, ip: null, input: at(200, 15) })).toBe("none");
    });

    test("a release below the strip tears off, even with an insertion point", () => {
        expect(decideTabRelease({ ...base, input: at(200, 30 + TEAR_PAST_PX + 1) })).toBe("tear-off");
    });

    test("within TEAR_PAST_PX below the strip does nothing", () => {
        expect(decideTabRelease({ ...base, input: at(200, 30 + TEAR_PAST_PX) })).toBe("none");
    });

    test("beside or above the strip does nothing", () => {
        expect(decideTabRelease({ ...base, input: at(600, 15) })).toBe("none");
        expect(decideTabRelease({ ...base, input: at(200, -20) })).toBe("none");
    });

    test("a lone tab never tears off", () => {
        expect(decideTabRelease({ ...base, tabCount: 1, input: at(200, 200) })).toBe("none");
    });

    test("Escape aborts, wherever the release is", () => {
        expect(decideTabRelease({ ...base, escaped: true, input: at(200, 15) })).toBe("abort");
        expect(decideTabRelease({ ...base, escaped: true, input: at(200, 200) })).toBe("abort");
    });

    test("a host that can't tear off does nothing below the strip", () => {
        expect(decideTabRelease({ ...base, canTearOff: false, input: at(200, 200) })).toBe("none");
        expect(decideTabRelease({ ...base, canTearOff: false, input: at(200, 15) })).toBe("reorder");
    });

    test("with no strip rect nothing happens", () => {
        expect(decideTabRelease({ ...base, stripRect: null, input: at(200, 200) })).toBe("none");
    });
});

// ── the window-tab drag session ──────────────────────────────────────────────

describe("window-tab drag session", () => {
    afterEach(() => endDrag("cancel"));

    test("start begins a window-tab session with its tab, workspace and eligibility", () => {
        startWindowTabDrag("tab-a", "ws-1", true);
        expect(session()).toMatchObject({
            kind: "window-tab",
            source: { tabId: "tab-a", wsId: "ws-1" },
            payload: { crossWindow: true },
            released: false,
        });
        expect(draggedWindowTabId()).toBe("tab-a");
    });

    test("a lone-tab drag is not cross-window eligible", () => {
        startWindowTabDrag("tab-a", "ws-1", false);
        expect(session()?.payload?.crossWindow).toBe(false);
    });

    test("the source's release keeps the session but no tab counts as dragged", () => {
        startWindowTabDrag("tab-a", "ws-1", true);
        releaseWindowTabDrag();
        expect(session()?.released).toBe(true);
        expect(draggedWindowTabId()).toBeNull();
    });

    test("the tab bar's monitor ends it", () => {
        startWindowTabDrag("tab-a", "ws-1", true);
        releaseWindowTabDrag();
        endWindowTabDrag("drop");
        expect(session()).toBeNull();
    });

    test("never releases or ends another kind of drag", () => {
        beginDrag("tile", { nodeId: "n1" });
        releaseWindowTabDrag();
        endWindowTabDrag("drop");
        expect(session()).toMatchObject({ kind: "tile", released: false });
        expect(draggedWindowTabId()).toBeNull();
    });

    test("a stranded window-tab drag stops counting once another drag begins", () => {
        startWindowTabDrag("tab-a", "ws-1", true);
        beginDrag("tile", { nodeId: "n1" });
        expect(draggedWindowTabId()).toBeNull();
    });
});

// ── markTabLanded ─────────────────────────────────────────────────────────────
//
// The tab that just landed is marked (and bounces) for as long as the bounce lasts at this window's Animations
// setting, as a pane tab is. It was 400 ms whatever the setting said.

describe("markTabLanded", () => {
    beforeEach(() => {
        vi.useFakeTimers();
    });
    afterEach(() => {
        vi.runOnlyPendingTimers();
        vi.useRealTimers();
        setAnimationSettings({});
    });

    test("marks the tab for the bounce's designed time at the default setting", () => {
        markTabLanded("t1");
        expect(bouncingTabId()).toBe("t1");
        vi.advanceTimersByTime(LANDING_BOUNCE_MS - 1);
        expect(bouncingTabId()).toBe("t1");
        vi.advanceTimersByTime(1);
        expect(bouncingTabId()).toBeNull();
    });

    test("follows the Animations setting: half the time at Quick, half as long again at Slow", () => {
        setAnimationSettings({ "animation:preset": "quick" });
        markTabLanded("t1");
        vi.advanceTimersByTime(LANDING_BOUNCE_MS / 2 - 1);
        expect(bouncingTabId()).toBe("t1");
        vi.advanceTimersByTime(1);
        expect(bouncingTabId()).toBeNull();

        setAnimationSettings({ "animation:preset": "slow" });
        markTabLanded("t2");
        vi.advanceTimersByTime(LANDING_BOUNCE_MS * 1.5 - 1);
        expect(bouncingTabId()).toBe("t2");
        vi.advanceTimersByTime(1);
        expect(bouncingTabId()).toBeNull();
    });

    test("is over at once with animations off", () => {
        setAnimationSettings({ "animation:preset": "off" });
        markTabLanded("t1");
        expect(bouncingTabId()).toBe("t1");
        vi.advanceTimersByTime(0);
        expect(bouncingTabId()).toBeNull();
    });

    test("a second landing starts the time again: the first one's end does not cut it short", () => {
        markTabLanded("t1");
        vi.advanceTimersByTime(LANDING_BOUNCE_MS - 100);
        markTabLanded("t2");
        vi.advanceTimersByTime(100);
        expect(bouncingTabId()).toBe("t2");
        vi.advanceTimersByTime(LANDING_BOUNCE_MS - 100);
        expect(bouncingTabId()).toBeNull();
    });
});
