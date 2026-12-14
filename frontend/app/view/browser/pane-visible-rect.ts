// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The part of a Browser pane's placeholder that is actually on screen, in CSS px.
 *
 * The page is a native surface drawn above the DOM, so it is not cut by anything the DOM cuts: an ancestor with
 * `overflow: hidden` or a scroller, the window's edge. It takes whatever rect the host is sent. Sending the
 * placeholder's raw rect lets the page spill out of the pane's chrome whenever the placeholder is larger than
 * what the chrome shows (a pane mid-animation inside a clipping frame, a pane scrolled partly out of view, a layout
 * that is momentarily wider than the window). This is the one place that cuts it: the rect is intersected with the
 * window and with every clipping ancestor the placeholder is laid out inside, before it goes anywhere.
 */

/** A rect in CSS px, as `getBoundingClientRect` reports it. */
export interface CssBox {
    x: number;
    y: number;
    width: number;
    height: number;
}

/** What cut a rect, for the host's log: the placeholder was not what showed. */
export type ClipCause = "window" | "ancestor";

export interface VisibleRect {
    rect: CssBox;
    /** Set when the rect is smaller than the placeholder: what cut it. */
    cut: ClipCause | null;
}

const EMPTY: CssBox = { x: 0, y: 0, width: 0, height: 0 };

/** `box` intersected with the edges `left`..`right`, `top`..`bottom` (empty when nothing is left). */
function intersect(box: CssBox, left: number, top: number, right: number, bottom: number): CssBox {
    const l = Math.max(box.x, left);
    const t = Math.max(box.y, top);
    const r = Math.min(box.x + box.width, right);
    const b = Math.min(box.y + box.height, bottom);
    return r > l && b > t ? { x: l, y: t, width: r - l, height: b - t } : EMPTY;
}

/** Whether an `overflow` value cuts what is drawn inside the box (anything but `visible`). */
const clips = (overflow: string): boolean => overflow !== "" && overflow !== "visible";

/**
 * `placeholder`'s rect cut to what shows: the window's viewport, and the padding box of each ancestor that clips on
 * an axis (`overflow` other than `visible`), on that axis only. An absolutely positioned placeholder is cut only by
 * ancestors from its containing block up, a fixed one only by the window, as the browser cuts the DOM.
 */
export function visibleRect(placeholder: Element, raw: CssBox, win: { innerWidth: number; innerHeight: number } = window): VisibleRect {
    let box = intersect(raw, 0, 0, win.innerWidth, win.innerHeight);
    let cut: ClipCause | null = box.width < raw.width || box.height < raw.height ? "window" : null;
    const own = getComputedStyle(placeholder).position;
    // A fixed placeholder is cut by the window alone. An absolutely positioned one skips the ancestors below its
    // containing block (the nearest positioned one), which cuts it like any other.
    if (own === "fixed") return { rect: box, cut };
    let skipping = own === "absolute";
    for (let node = placeholder.parentElement; node && node !== document.documentElement; node = node.parentElement) {
        if (box.width <= 0 || box.height <= 0) break;
        const style = getComputedStyle(node);
        if (skipping) {
            if (style.position === "static") continue;
            skipping = false;
        }
        const x = clips(style.overflowX);
        const y = clips(style.overflowY);
        if (!x && !y) continue;
        const r = node.getBoundingClientRect();
        const border = (side: string): number => Number.parseFloat(style.getPropertyValue(`border-${side}-width`)) || 0;
        const next = intersect(
            box,
            x ? r.left + border("left") : -Infinity,
            y ? r.top + border("top") : -Infinity,
            x ? r.right - border("right") : Infinity,
            y ? r.bottom - border("bottom") : Infinity,
        );
        if (next.width < box.width || next.height < box.height) cut = "ancestor";
        box = next;
    }
    return { rect: box, cut };
}
