// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, test, expect, beforeEach, afterEach, vi } from "vitest";
import {
    insertionPoint,
    setInsertionPoint,
    bouncingTabId,
    markTabLanded,
    computeInsertionPoint,
    gapGlideMs,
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
import { MEASURE_FADE, measureTask } from "@/app/element/measure-scheduler";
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
    const base = { escaped: false, ip, stripRect: strip, tabCount: 3, draggedTabId: "tab-c", canTearOff: true, viewportWidth: 800 };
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

    test("within TEAR_PAST_PX below the strip stays", () => {
        expect(decideTabRelease({ ...base, input: at(200, 30 + TEAR_PAST_PX) })).toBe("stay");
    });

    // The margin above and to the sides is one tab's height: the strip's, 30 here.
    test.each([
        ["beside the strip, in the window", 600, 15, "stay"],
        ["just above the window", 200, -1, "stay"],
        ["above, at the margin", 200, -30, "stay"],
        ["above, past the margin", 200, -31, "outside"],
        ["left, at the margin", -30, 15, "stay"],
        ["left, past the margin", -31, 15, "outside"],
        ["right, at the margin", 829, 15, "stay"],
        ["right, past the margin", 830, 15, "outside"],
        ["on a monitor above and to the left", -1500, -900, "outside"],
    ])("a release %s", (_where, x, y, release) => {
        expect(decideTabRelease({ ...base, input: at(x, y) })).toBe(release);
    });

    test("below the strip tears off beside the window too", () => {
        expect(decideTabRelease({ ...base, input: at(1200, 200) })).toBe("tear-off");
        expect(decideTabRelease({ ...base, input: at(-400, 200) })).toBe("tear-off");
    });

    test("a maximized window: its top edge is still the strip, and a monitor above is outside", () => {
        const wide = { ...base, viewportWidth: 1920, stripRect: { left: 0, right: 1500, top: 0, bottom: 30 } };
        expect(decideTabRelease({ ...wide, input: at(200, 0) })).toBe("reorder");
        expect(decideTabRelease({ ...wide, input: at(1700, 0) })).toBe("stay");
        expect(decideTabRelease({ ...wide, input: at(200, -500) })).toBe("outside");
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

// ── the tab rects of a drag ───────────────────────────────────────────────────
//
// A window-tab drag asks for the insertion point on every pointer move, and each ask read every tab's rect.
// The rects are kept for the drag (app/drag/drag-rects.ts) and read again only when the strip's layout may
// have changed.

describe("the tab rects of a window-tab drag", () => {
    let reads = 0;
    /** A tab at `left`, `width` wide, that counts how often its rect is read; `move` puts it elsewhere. */
    function countedTab(id: string, left: number, width: number) {
        const at = { left };
        const el = document.createElement("div");
        el.getBoundingClientRect = () => {
            reads++;
            return { left: at.left, width, right: at.left + width, top: 0, bottom: 30, height: 30, x: at.left, y: 0, toJSON: () => {} };
        };
        tabWrapperRefs.set(id, el);
        return { move: (to: number) => void (at.left = to) };
    }
    /** `n` pointer moves across the strip. */
    const moves = (n: number) => {
        for (let i = 0; i < n; i++) computeInsertionPoint(10 + i * 3);
    };

    beforeEach(() => {
        reads = 0;
        tabWrapperRefs.clear();
        setInsertionPoint(null);
    });
    afterEach(() => {
        endDrag("cancel");
        tabWrapperRefs.clear();
        setInsertionPoint(null);
        vi.useRealTimers();
        setAnimationSettings({});
    });

    test("are read once for the drag, however many pointer moves ask", () => {
        countedTab("a", 0, 100);
        countedTab("b", 100, 100);
        countedTab("c", 200, 100);
        beginDrag("window-tab", { tabId: "dragged" });
        moves(50);
        expect(reads).toBe(3);
    });

    test("give the same insertion points as fresh reads do", () => {
        countedTab("a", 0, 100);
        countedTab("b", 100, 100);
        const fresh = [20, 60, 120, 180, 260].map((x) => computeInsertionPoint(x));
        beginDrag("window-tab", { tabId: "dragged" });
        expect([20, 60, 120, 180, 260].map((x) => computeInsertionPoint(x))).toEqual(fresh);
    });

    test("are read every time when no drag is in progress, and again after a drag has ended", () => {
        countedTab("a", 0, 100);
        countedTab("b", 100, 100);
        moves(5);
        expect(reads).toBe(10);
        beginDrag("window-tab", { tabId: "dragged" });
        moves(5);
        expect(reads).toBe(12);
        endDrag("drop");
        moves(1);
        expect(reads).toBe(14);
    });

    test("are read again when the strip scrolls or the window is resized", () => {
        const a = countedTab("a", 0, 100);
        countedTab("b", 100, 100);
        beginDrag("window-tab", { tabId: "dragged" });
        expect(computeInsertionPoint(60)).toEqual({ beforeTabId: "a", afterTabId: "b" });
        // The strip scrolled: the tabs are elsewhere now.
        a.move(80);
        document.dispatchEvent(new Event("scroll"));
        expect(reads).toBe(2);
        computeInsertionPoint(60);
        expect(reads).toBe(4);
        window.dispatchEvent(new Event("resize"));
        computeInsertionPoint(60);
        expect(reads).toBe(6);
    });

    test("are read on every move while a new insertion point glides its gap open, and kept once it is open", () => {
        vi.useFakeTimers();
        countedTab("a", 0, 100);
        countedTab("b", 100, 100);
        beginDrag("window-tab", { tabId: "dragged" });
        // The first place: its gap opens, and the tabs move for as long as it glides.
        setInsertionPoint(computeInsertionPoint(20));
        expect(reads).toBe(2);
        setInsertionPoint(computeInsertionPoint(25));
        setInsertionPoint(computeInsertionPoint(30));
        expect(reads).toBe(6);
        vi.advanceTimersByTime(gapGlideMs() - 1);
        setInsertionPoint(computeInsertionPoint(31));
        expect(reads).toBe(8);
        // The gap is open: the tabs are read where they came to rest, and kept. The same place, a new object each move.
        vi.advanceTimersByTime(1);
        setInsertionPoint(computeInsertionPoint(35));
        setInsertionPoint(computeInsertionPoint(40));
        expect(reads).toBe(10);
        // Past the first tab's centre: the gap opens elsewhere, and glides again.
        setInsertionPoint(computeInsertionPoint(60));
        expect(insertionPoint()).toEqual({ beforeTabId: "a", afterTabId: "b" });
        expect(reads).toBe(10);
        computeInsertionPoint(61);
        computeInsertionPoint(61);
        expect(reads).toBe(14);
        vi.advanceTimersByTime(gapGlideMs());
        computeInsertionPoint(61);
        computeInsertionPoint(61);
        expect(reads).toBe(16);
        // No place at all: the gap closes, and the tabs glide back.
        setInsertionPoint(null);
        computeInsertionPoint(61);
        computeInsertionPoint(61);
        expect(reads).toBe(20);
    });

    test("give the place the tabs at rest give, not the place they had part of the way through the glide", () => {
        vi.useFakeTimers();
        countedTab("a", 0, 100);
        const b = countedTab("b", 100, 100);
        beginDrag("window-tab", { tabId: "dragged" });
        // The gap opens before "a", and "b" glides to the right of where it was.
        setInsertionPoint(computeInsertionPoint(20));
        b.move(104);
        // A pointer move part of the way: "b" is centred on 154.
        expect(computeInsertionPoint(156)).toEqual({ beforeTabId: "b", afterTabId: null });
        b.move(124);
        vi.advanceTimersByTime(gapGlideMs());
        // At rest it is centred on 174, so the same pointer is before it.
        expect(computeInsertionPoint(156)).toEqual({ beforeTabId: "a", afterTabId: "b" });
        expect(computeInsertionPoint(160)).toEqual({ beforeTabId: "a", afterTabId: "b" });
    });

    test("wait for the glide as long as it takes at the window's Animations setting", () => {
        vi.useFakeTimers();
        const base = gapGlideMs();
        setAnimationSettings({ "animation:preset": "slow" });
        expect(gapGlideMs()).toBeGreaterThan(base);
        countedTab("a", 0, 100);
        beginDrag("window-tab", { tabId: "dragged" });
        setInsertionPoint(computeInsertionPoint(20));
        expect(reads).toBe(1);
        vi.advanceTimersByTime(base);
        moves(2);
        expect(reads).toBe(3);
        vi.advanceTimersByTime(gapGlideMs() - base);
        moves(3);
        expect(reads).toBe(4);
    });

    test("are read again after a look at the layout has run: a tab came, went or changed its width", async () => {
        countedTab("a", 0, 100);
        countedTab("b", 100, 100);
        beginDrag("window-tab", { tabId: "dragged" });
        moves(3);
        expect(reads).toBe(2);
        const look = measureTask(MEASURE_FADE, () => {});
        look.request();
        await new Promise((r) => requestAnimationFrame(r));
        moves(3);
        expect(reads).toBe(4);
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
