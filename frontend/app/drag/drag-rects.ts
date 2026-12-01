// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An element's rect, read once for as long as it holds during a drag.
 *
 * A drag asks where the same elements are on every pointer move, and each ask is a layout read. While a drag
 * is in progress (gesture.ts) the answer is kept, and dropped when it may have changed: the page scrolled, the
 * window was resized, a look at the layout ran (measure-scheduler.ts: every change to a strip asks for one), the
 * caller says so, or the drag ended. With no drag in progress nothing is kept.
 *
 * A change that glides (a gap that opens over 100 ms) moves the elements for a while. A rect read part of the
 * way is not where the element comes to rest, so nothing is kept until the caller's glide is over.
 */

import { untrack } from "solid-js";
import { gestureOn, onGesture } from "./gesture";

const rects = new Map<Element, DOMRect>();
let watching = false;
/** Set while a glide the caller named is under way: the elements are still moving. */
let gliding: ReturnType<typeof setTimeout> | undefined;

function glideOver(): void {
    clearTimeout(gliding);
    gliding = undefined;
}

/**
 * Forget every kept rect: the layout may have changed. With `glideMs`, the change glides for that long, and
 * no rect is kept before it is over.
 */
export function invalidateDragRects(glideMs = 0): void {
    rects.clear();
    if (glideMs <= 0 || !untrack(() => gestureOn("drag"))) return;
    watch();
    clearTimeout(gliding);
    gliding = setTimeout(glideOver, glideMs);
}

// Installed with the first drag that asks, so importing this module has no side effects.
function watch(): void {
    if (watching) return;
    watching = true;
    onGesture("drag", (on) => {
        if (on) return;
        invalidateDragRects();
        glideOver();
    });
    if (typeof window === "undefined") return;
    const changed = () => invalidateDragRects();
    window.addEventListener("resize", changed);
    // A scroll does not bubble: caught on its way down, whichever box scrolls.
    window.addEventListener("scroll", changed, { capture: true, passive: true });
}

/** `el`'s rect in the viewport: measured, or the one kept for the drag in progress. Do not change it. None for no element. */
export function dragRect(el: Element): DOMRect;
export function dragRect(el: Element | null | undefined): DOMRect | undefined;
export function dragRect(el: Element | null | undefined): DOMRect | undefined {
    if (!el) return undefined;
    if (!untrack(() => gestureOn("drag"))) return el.getBoundingClientRect();
    watch();
    if (gliding !== undefined) return el.getBoundingClientRect();
    let rect = rects.get(el);
    if (!rect) rects.set(el, (rect = el.getBoundingClientRect()));
    return rect;
}
