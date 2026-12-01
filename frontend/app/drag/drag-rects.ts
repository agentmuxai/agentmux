// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An element's rect, read once for as long as it holds during a drag.
 *
 * A drag asks where the same elements are on every pointer move, and each ask is a layout read. While a drag
 * is in progress (gesture.ts) the answer is kept, and dropped when it may have changed: the page scrolled, the
 * window was resized, a look at the layout ran (measure-scheduler.ts: every change to a strip asks for one), the
 * caller says so, or the drag ended. With no drag in progress nothing is kept.
 */

import { untrack } from "solid-js";
import { gestureOn, onGesture } from "./gesture";

const rects = new Map<Element, DOMRect>();
let watching = false;

/** Forget every kept rect: the layout may have changed. */
export function invalidateDragRects(): void {
    rects.clear();
}

// Installed with the first drag that asks, so importing this module has no side effects.
function watch(): void {
    if (watching) return;
    watching = true;
    onGesture("drag", (on) => {
        if (!on) invalidateDragRects();
    });
    if (typeof window === "undefined") return;
    window.addEventListener("resize", invalidateDragRects);
    // A scroll does not bubble: caught on its way down, whichever box scrolls.
    window.addEventListener("scroll", invalidateDragRects, { capture: true, passive: true });
}

/** `el`'s rect in the viewport: measured, or the one kept for the drag in progress. Do not change it. None for no element. */
export function dragRect(el: Element): DOMRect;
export function dragRect(el: Element | null | undefined): DOMRect | undefined;
export function dragRect(el: Element | null | undefined): DOMRect | undefined {
    if (!el) return undefined;
    if (!untrack(() => gestureOn("drag"))) return el.getBoundingClientRect();
    watch();
    let rect = rects.get(el);
    if (!rect) rects.set(el, (rect = el.getBoundingClientRect()));
    return rect;
}
