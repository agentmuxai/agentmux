// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The geometry of a small panel attached to a pane's corner, as pure functions on device pixels (no DOM, no host).
 * One box is computed per panel, snapped outward to the device grid once; the panel's position, the hole the host cuts
 * for it in the native page, and the strip the page leaves free when the host cannot cut are all derived from that
 * one box, so they cannot disagree (docs/specs/SPEC_PANE_ATTACHED_PANEL_SIZE_TAG_2026_12_05.md, sections 5 and 6.2).
 */

/** A rectangle in device px. */
export interface DeviceRect {
    x: number;
    y: number;
    width: number;
    height: number;
}

export type PanelAnchor = "bottom-left" | "bottom-right" | "top-left" | "top-right";

/** A panel's size in CSS px. */
export interface PanelSize {
    w: number;
    h: number;
}

/** `css` CSS px as device px: the one rounding used for a pane's own rectangle. */
export function toDevice(css: number, dpr: number): number {
    return Math.round(css * dpr);
}

/** The smallest rectangle on the device grid that contains `r`: start floored, end ceiled. */
export function snapOut(r: DeviceRect): DeviceRect {
    const x = Math.floor(r.x);
    const y = Math.floor(r.y);
    return { x, y, width: Math.ceil(r.x + r.width) - x, height: Math.ceil(r.y + r.height) - y };
}

/** A CSS-px rectangle (as `getBoundingClientRect` gives it) as the device pixels the browser paints it on: each edge
 *  rounded to the nearest device px, the way Chromium pixel-snaps a box. A hole cut for a panel must be this box, not
 *  the rectangle snapped outward: a hole wider than the painted panel shows the pane's background beside it. */
export function paintBox(r: { x: number; y: number; width: number; height: number }, dpr: number): DeviceRect {
    const x0 = Math.round(r.x * dpr);
    const y0 = Math.round(r.y * dpr);
    return { x: x0, y: y0, width: Math.round((r.x + r.width) * dpr) - x0, height: Math.round((r.y + r.height) * dpr) - y0 };
}

/** The part of `a` that is inside `b`, or null when they do not overlap (or either has no area). */
export function intersect(a: DeviceRect, b: DeviceRect): DeviceRect | null {
    if (a.width <= 0 || a.height <= 0 || b.width <= 0 || b.height <= 0) return null;
    const x0 = Math.max(a.x, b.x);
    const y0 = Math.max(a.y, b.y);
    const x1 = Math.min(a.x + a.width, b.x + b.width);
    const y1 = Math.min(a.y + a.height, b.y + b.height);
    return x1 > x0 && y1 > y0 ? { x: x0, y: y0, width: x1 - x0, height: y1 - y0 } : null;
}

/**
 * Where a panel of `size` CSS px sits in `frame` (device px): at `anchor`, `inset` CSS px from the two edges of
 * that corner, snapped outward to the device grid. The box is never smaller than the panel's CSS size, whatever the
 * scale. It may reach outside a frame that is smaller than the panel; `holeIn` clips it to the page.
 */
export function panelRect(frame: DeviceRect, anchor: PanelAnchor, size: PanelSize, inset: number, dpr: number): DeviceRect {
    const w = size.w * dpr;
    const h = size.h * dpr;
    const gap = inset * dpr;
    const x = anchor.endsWith("left") ? frame.x + gap : frame.x + frame.width - gap - w;
    const y = anchor.startsWith("top") ? frame.y + gap : frame.y + frame.height - gap - h;
    return snapOut({ x, y, width: w, height: h });
}

/** The hole a panel needs in the native page `page` (both in the same device px): the panel's box clipped to the
 *  page, or null when the panel is not over the page, so there is nothing to cut. */
export function holeIn(box: DeviceRect, page: DeviceRect): DeviceRect | null {
    return intersect(box, page);
}

/** `r` relative to `origin`'s top-left corner (a hole is sent in pane-local px). */
export function toLocal(r: DeviceRect, origin: DeviceRect): DeviceRect {
    return { x: r.x - origin.x, y: r.y - origin.y, width: r.width, height: r.height };
}

/** How far (CSS px) a page must stop short of its pane's edge to leave `size` free at `anchor`, plus `clearance`:
 *  the strip used where the host cannot cut a hole. Panels on the top edge take the top, the others the bottom;
 *  the strip is for the bottom edge only, so a top-anchored panel needs none from the bottom. */
export function stripCss(anchor: PanelAnchor, size: PanelSize, inset: number, clearance: number): number {
    return anchor.startsWith("bottom") ? Math.ceil(size.h + inset + clearance) : 0;
}
