// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createSignal, untrack } from "solid-js";
import { dragRect, invalidateDragRects } from "@/app/drag/drag-rects";
import { LANDING_BOUNCE_MS } from "@/app/element/pane-tab-landing";
import { scaledMs } from "@/app/motion/motion";
import { DURATION_FAST_MS } from "@/app/motion/tokens";
import { beginDrag, endDrag, isUnderway, markReleased, session, type DragEndReason } from "@/app/drag/drag-session";


/** Half the gap opened on each side of an insertion point (px). Total visual gap = 2 × GAP_PX. */
export const GAP_PX = 12;

// ── Shared drag state ──────────────────────────────────────────────────────

// A window-tab drag lives on the drag session.
// docs/specs/SPEC_DRAG_AND_DROP_CONSOLIDATION_2026_09_27.md §5.1.

/** `crossWindow` is false for a lone-tab drag, which only the native strip merge may handle. */
export function startWindowTabDrag(tabId: string, wsId: string, crossWindow: boolean): void {
    beginDrag("window-tab", { tabId, wsId }, { crossWindow });
}

/**
 * The source's onDrop. pragmatic fires it for every release, before the tab
 * bar's monitor, so the session is only marked released; the monitor ends it.
 */
export function releaseWindowTabDrag(): void {
    if (session()?.kind === "window-tab") markReleased();
}

export function endWindowTabDrag(reason: DragEndReason): void {
    if (session()?.kind === "window-tab") endDrag(reason);
}

/** The window tab this window is dragging, until its source releases it. Reactive. */
export function draggedWindowTabId(): string | null {
    return isUnderway("window-tab") ? (session()?.source?.tabId ?? null) : null;
}

// ── Insertion point ────────────────────────────────────────────────────────
// The gap between two tabs where the dragged tab will land.
// null  beforeTabId → gap is before the very first tab
// null  afterTabId  → gap is after the very last tab

export type InsertionPoint = {
    beforeTabId: string | null;
    afterTabId: string | null;
};

const [insertionPoint, writeInsertionPoint] = createSignal<InsertionPoint | null>(null);
export { insertionPoint };
/**
 * How long the gap of a new insertion point glides for (tabbar.scss: the tab wrapper's padding, `--duration-fast`),
 * with room for the frame that starts it.
 */
export const gapGlideMs = (): number => scaledMs(DURATION_FAST_MS) + 50;

/**
 * Where the dragged tab would be inserted. A new place glides its gap open, which moves the tabs: the rects kept
 * for the drag go, and the tabs are read where they are until the gap is open.
 */
export function setInsertionPoint(next: InsertionPoint | null): void {
    const was = untrack(insertionPoint);
    const moved = was?.beforeTabId !== next?.beforeTabId || was?.afterTabId !== next?.afterTabId || !was !== !next;
    if (moved) invalidateDragRects(untrack(gapGlideMs));
    writeInsertionPoint(next);
}

// Which tab (by id) should play the landing bounce animation.
const [bouncingTabId, setBouncingTabId] = createSignal<string | null>(null);
export { bouncingTabId };
let bounceTimer: ReturnType<typeof setTimeout> | undefined;

/**
 * `tabId` has just landed in the strip: it plays the landing bounce, and is marked for as long as the bounce
 * lasts at this window's Animations setting, as a pane tab is (pane-tab-landing.ts). Only that setting counts:
 * the OS preference does not shorten it. A second landing starts the time again.
 */
export function markTabLanded(tabId: string): void {
    clearTimeout(bounceTimer);
    setBouncingTabId(tabId);
    bounceTimer = setTimeout(() => setBouncingTabId(null), scaledMs(LANDING_BOUNCE_MS));
}

// Which tab (by id), if any, a pane (tile) drag is currently hovering in
// the tab bar. Drives the `.tile-drop-hover` pulse (see tabbar.scss) — the
// "tab blinks" beat of SPEC_PANE_DRAG_TO_TAB_2026_07_10.md, shown during
// the spring-switch dwell. Set/cleared by DroppableTab's tile drop target.
export const [hoveredDropTabId, setHoveredDropTabId] = createSignal<string | null>(null);

// How long a pane drag must dwell over a tab before the UI spring-switches
// to it (the blink plays during this window). Modeled on browser/VS Code
// spring-loading.
//
// A floater's redock has no such dwell: the window it is over shows its landing
// guides at once (workspace/redock-arming.ts).
// SPEC_FLOATING_PANE_REDOCK_DWELL_2026_09_09.md §3.1.
export const SPRING_SWITCH_MS = 500;

// Tabs whose LayoutModel.activeDrag was force-set by a mid-drag spring
// switch (DroppableTab) so their TileLayout overlay accepts the foreign
// pane. TileLayout's own drag-end cleanup only resets the SOURCE tab's
// model — tabbar.tsx's tile monitor resets these at end of drag.
export const dragActivatedTabIds = new Set<string>();

// Registry of tab wrapper elements, keyed by tabId.
export const tabWrapperRefs = new Map<string, HTMLDivElement>();

// ── Utilities ──────────────────────────────────────────────────────────────

/**
 * Returns the insertion point (gap) closest to clientX.
 * Gaps considered: before first tab, between each pair, after last tab.
 * The dragged tab is excluded from the registry scan.
 */
export function computeInsertionPoint(clientX: number): InsertionPoint | null {
    const dragged = draggedWindowTabId();
    const tabs: { tabId: string; left: number; right: number }[] = [];
    for (const [tabId, el] of tabWrapperRefs) {
        if (tabId === dragged) continue;
        // Every tab, on every pointer move of the drag: read once until the strip's layout changes (drag-rects.ts).
        const rect = dragRect(el);
        tabs.push({ tabId, left: rect.left, right: rect.right });
    }
    if (tabs.length === 0) return null;
    tabs.sort((a, b) => a.left - b.left);

    // Threshold on each remaining tab's CENTER, not the inter-tab gap.
    //
    // The dragged tab stays in the strip at opacity 0.35 (it is not
    // collapsed — see tabbar.scss `.tab-dragging`) but is excluded from
    // `tabs` above. A gap-midpoint approach therefore measured the cursor
    // against the empty *space the dragged tab still occupies*, which made
    // the "cross to move" threshold land ~1.5–2 tab-widths away and depend
    // on where the tab was grabbed — the reported "drag across 1 tab
    // doesn't move, across 2 moves 1" / "too tight" symptom.
    //
    // Center-thresholding is the standard tab-reorder rule: the insertion
    // lands before the first remaining tab whose center is to the RIGHT of
    // the cursor; if the cursor is past every center, it appends after the
    // last tab. Crossing a neighbour's center (~1 tab of travel from an
    // adjacent grab) commits the move, which matches the natural mental
    // model.
    for (let i = 0; i < tabs.length; i++) {
        const center = (tabs[i].left + tabs[i].right) / 2;
        if (clientX < center) {
            return {
                beforeTabId: i === 0 ? null : tabs[i - 1].tabId,
                afterTabId: tabs[i].tabId,
            };
        }
    }
    // Past every center → after the last tab.
    return { beforeTabId: tabs[tabs.length - 1].tabId, afterTabId: null };
}

// Pixels past the tab strip's bottom edge before a drag becomes a
// tear-off (Chrome uses a similar small threshold). 24 px is enough
// to filter out brief excursions while the user is still hunting for
// the drop position; small enough that the tear feels intentional.
// See docs/specs/SPEC_TAB_TEAR_OFF_SIZE_PRESERVATION_2026_04_26 §4.1.
// Pixels past the tab bar's bottom edge before tear-off triggers. Was
// 24px historically, which left a ~24-pixel zone where the user saw
// only the OS drag image with no real window. Lowered to 5 to match
// Chrome's perceived-instant tear-off (just enough to filter trembles).
// Spec: SPEC_TAB_TEAROFF_POSITION_AND_PAINT_2026-05-07.md §4.2.
export const TEAR_PAST_PX = 5;

type TabRelease = "abort" | "tear-off" | "reorder" | "outside" | "stay" | "none";

/**
 * What releasing a window-tab drag does, from the strip's rect and the
 * release point. It tears off below the strip, and out of the window above or
 * beside it past a margin of one tab's height ("outside": the window's drag
 * monitor tears it off, or merges it into the window it is over). Anywhere
 * else off the strip the tab "stay"s: a drift of a few pixels while
 * reordering tears nothing off. `ip` is the last computed insertion point: it tracks the
 * cursor's X only, so it can be set even for a release below the strip.
 */
export function decideTabRelease(r: {
    escaped: boolean;
    ip: InsertionPoint | null;
    input: { clientX: number; clientY: number };
    stripRect: { left: number; right: number; top: number; bottom: number } | null;
    tabCount: number;
    draggedTabId: string | null;
    /** The host can open a torn-off tab as its own window (`HostCaps.tearOff`). */
    canTearOff: boolean;
    viewportWidth: number;
}): TabRelease {
    if (r.escaped) return "abort";
    const { input, stripRect: rect } = r;
    const dropInsideBar =
        rect != null &&
        input.clientY >= rect.top && input.clientY <= rect.bottom &&
        input.clientX >= rect.left && input.clientX <= rect.right;
    // Lone tabs never tear: it would trade one single-tab window for another
    // and strand the source. Their cross-window exit is the host mouse-hook
    // remount.
    const releasedBelowStrip = rect != null && input.clientY > rect.bottom + TEAR_PAST_PX;
    if (r.canTearOff && !dropInsideBar && releasedBelowStrip && r.draggedTabId != null && r.tabCount > 1) return "tear-off";
    if (dropInsideBar && r.ip != null && r.draggedTabId != null) return "reorder";
    if (rect == null || dropInsideBar || releasedBelowStrip) return "none";
    const margin = rect.bottom - rect.top;
    const { clientX: x, clientY: y } = input;
    return y < -margin || x < -margin || x >= r.viewportWidth + margin ? "outside" : "stay";
}

/**
 * Convert an insertion point to a numeric index into `tabs` for a tab
 * arriving from ANOTHER workspace (cross-window merge / remount). The
 * incoming tab isn't in `tabs`, so no removal-shift adjustment is needed
 * (unlike an in-strip reorder, `executeReorder` in tab-reorder.ts).
 * A null insertion point (or unknown afterTabId) appends at the end.
 */
export function insertionPointToIndex(ip: InsertionPoint | null, tabs: string[]): number {
    if (!ip) return tabs.length;
    if (ip.beforeTabId === null) return 0;
    if (ip.afterTabId === null) return tabs.length;
    const idx = tabs.indexOf(ip.afterTabId);
    return idx < 0 ? tabs.length : idx;
}
