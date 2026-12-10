// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether the app window is being resized right now.
 *
 * While it is, work that doesn't change what's on screen can wait: window
 * tabs kept laid out but not shown skip layout (workspace.tsx), because laying
 * every tab out on every frame of a drag starved the renderer — 30 frames
 * instead of ~96 with 16 terminals across five tabs, and the newly exposed
 * area showed the page background until the frame arrived
 * (docs/analysis/ANALYSIS_WINDOW_RESIZE_REPAINT_LAG_2026_10_06.md).
 *
 * The browser's `resize` event drives it: it fires once per frame for a drag,
 * a maximize, a snap or a programmatic resize alike, and before that frame's
 * style and layout, so the first frame of a resize already benefits.
 */

import { createEffect, createRoot, createSignal, on, untrack } from "solid-js";
import { gestureSource, onGesture } from "@/app/drag/gesture";
import { chromeZoomAtom } from "@/app/store/chrome-zoom";

/** How long after the last `resize` event the window counts as settled. */
export const WINDOW_RESIZE_SETTLE_MS = 120;

const [resizing, setResizing] = createSignal(false);
let settleTimer: ReturnType<typeof setTimeout> | null = null;

/** True from the first `resize` event until `WINDOW_RESIZE_SETTLE_MS` after the last. */
export function windowResizing(): boolean {
    return resizing();
}

/** Record one resize step. Exported for tests and for resizes not seen as a `resize` event. */
export function noteWindowResize(): void {
    cancelDrain?.();
    cancelDrain = null;
    if (!resizing()) setResizing(true);
    if (settleTimer != null) clearTimeout(settleTimer);
    settleTimer = setTimeout(() => {
        settleTimer = null;
        setResizing(false);
        drainBehind();
    }, WINDOW_RESIZE_SETTLE_MS);
}

// Panes that skipped layout during a resize (a minimized pane's content, tilelayout.scss) and haven't caught up.
// They catch up one per idle period once the window settles, not all in one long frame.
const [behind, setBehind] = createSignal<ReadonlySet<string>>(new Set());
let cancelDrain: (() => void) | null = null;

/** A pane skipped layout during the resize: it counts as behind until it has caught up. */
export function markLayoutBehind(id: string): void {
    if (untrack(behind).has(id)) return;
    setBehind(new Set(untrack(behind)).add(id));
}

/** Several panes skipped layout at once (a magnify toggle puts every pane behind the maximized one out of layout):
 *  one update, not one per pane. */
export function markLayoutBehindMany(ids: readonly string[]): void {
    const current = untrack(behind);
    const next = new Set(current);
    for (const id of ids) next.add(id);
    if (next.size !== current.size) setBehind(next);
}

/** True while the pane has skipped layout and not yet caught up. */
export function layoutBehind(id: string): boolean {
    return behind().has(id);
}

/** Something other than the window (a splitter drag) ended: let the panes that waited for it catch up, unless the window is resizing again. */
export function settleLayoutBehind(): void {
    if (!untrack(resizing)) drainBehind();
}

// A splitter drag resizes slots on every frame as a window resize does, so the catch-up waits for it: a drain that ran
// under a drag would empty the queue while those panes stay hidden, and they would all lay out together when it ended.
let splitterDrag = false;

/** The window's splitter drag began (`true`) or its last one ended (`false`): the catch-up pauses, then resumes. */
function noteSplitterDrag(active: boolean): void {
    if (active === splitterDrag) return;
    splitterDrag = active;
    if (active) {
        cancelDrain?.();
        cancelDrain = null;
    } else settleLayoutBehind();
}

// Asked of the window (gesture.ts), once per drag: every pane member used to report the same drag for itself.
onGesture("splitter", noteSplitterDrag);
gestureSource("window-resize", resizing);

function drainBehind(): void {
    cancelDrain?.();
    cancelDrain = null;
    if (splitterDrag) return;
    cancelDrain = drainWhenIdle(() => {
        const [next] = untrack(behind);
        if (next == null) return false;
        const rest = new Set(untrack(behind));
        rest.delete(next);
        setBehind(rest);
        return rest.size > 0;
    });
}

let installedOn: Window | null = null;
let zoomWatched = false;

/** Start tracking `resize` events on `target`. Idempotent. */
export function installWindowResizeTracking(target: Window = window): void {
    if (installedOn === target) return;
    installedOn?.removeEventListener("resize", noteWindowResize);
    target.addEventListener("resize", noteWindowResize);
    installedOn = target;
    // A chrome zoom step resizes the area the tabs fill (the title and status bars change height), so every tab kept
    // laid out would lay out again: it counts as a resize, and hidden tabs wait for the burst to end.
    if (!zoomWatched) {
        zoomWatched = true;
        createRoot(() => createEffect(on(chromeZoomAtom, () => noteWindowResize(), { defer: true })));
    }
}

/** Test hook: forget all state. */
export function resetWindowResizeForTests(): void {
    if (settleTimer != null) clearTimeout(settleTimer);
    settleTimer = null;
    setResizing(false);
    cancelDrain?.();
    cancelDrain = null;
    splitterDrag = false;
    setBehind(new Set<string>());
    installedOn?.removeEventListener("resize", noteWindowResize);
    installedOn = null;
}

/**
 * Run `step` once per idle period until it returns false, so work deferred
 * during a resize catches up without one long frame. Returns a cancel.
 */
export function drainWhenIdle(step: () => boolean, timeoutMs = 250): () => void {
    let cancelled = false;
    let handle: number | ReturnType<typeof setTimeout> | null = null;
    const ric = typeof requestIdleCallback === "function" ? requestIdleCallback : null;
    const schedule = () => {
        if (cancelled) return;
        handle = ric ? ric(tick, { timeout: timeoutMs }) : setTimeout(tick, 16);
    };
    const tick = () => {
        handle = null;
        if (cancelled) return;
        if (step()) schedule();
    };
    schedule();
    return () => {
        cancelled = true;
        if (handle == null) return;
        if (ric && typeof handle === "number") cancelIdleCallback(handle);
        else clearTimeout(handle as ReturnType<typeof setTimeout>);
    };
}
