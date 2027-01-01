// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { FIT_MARGIN, FIT_MAX_K, fitScale } from "./atlas-layout";

/** Atlas's pan and zoom: the map's position and scale in the pane, as the Drone canvas keeps its own (drone-view.tsx). */
export interface Viewport {
    x: number;
    y: number;
    k: number;
}

/** Far enough out that a fleet of hundreds is still whole in a small pane. */
export const MIN_ZOOM = 0.05;
export const MAX_ZOOM = 2.5;

export const clampZoom = (k: number): number => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, k));

/** `view` scaled by `factor` about the point (`px`, `py`) of the pane, which stays where it is under the pointer. */
export function zoomAt(view: Viewport, px: number, py: number, factor: number): Viewport {
    const k = clampZoom(view.k * factor);
    const f = k / view.k;
    return { k, x: px - (px - view.x) * f, y: py - (py - view.y) * f };
}

/**
 * Where a map `extent` long at scale `k` starts in a pane `pane` long, as a zoom button leaves it. A map that fills the
 * pane is centred, so a click never leaves the content off to one side. A map that is smaller than the pane stays
 * where it is, only kept inside the pane: a map the person has moved is not slid back by a click.
 */
function zoomedOrigin(origin: number, extent: number, k: number, pane: number): number {
    const scaled = extent * k;
    if (scaled + FIT_MARGIN * 2 >= pane) return (pane - scaled) / 2;
    return Math.min(pane - FIT_MARGIN - scaled, Math.max(FIT_MARGIN, origin));
}

/**
 * `view` zoomed by `factor`, as the zoom buttons do: a map that fills the `w` by `h` pane is centred in it, and one
 * that still fits stays in place (zoomedOrigin), so the content is never left off to one side.
 */
export function zoomCentered(
    view: Viewport,
    factor: number,
    width: number,
    height: number,
    w: number,
    h: number
): Viewport {
    const k = clampZoom(view.k * factor);
    return { k, x: zoomedOrigin(view.x, width, k, w), y: zoomedOrigin(view.y, height, k, h) };
}

/**
 * How much of each of the map's gaps is left at scale `k`, when the fitted view's scale is `fitK`: all of it up to
 * the fitted view, and past it the share that keeps a gap the size it was on screen while the cards grow
 * (atlas-layout.ts `gapsAt` has the least a gap closes to).
 */
export function gapSpread(fitK: number, k: number): number {
    return fitK > 0 && k > fitK ? fitK / k : 1;
}

/** The key of the placed thing nearest the map point (`x`, `y`), by its top left; none when nothing is placed. */
export function nearestPlaced(
    placed: ReadonlyMap<string, { x: number; y: number }>,
    x: number,
    y: number
): string | undefined {
    let best: string | undefined;
    let least = Number.POSITIVE_INFINITY;
    for (const [key, p] of placed) {
        const d = (p.x - x) ** 2 + (p.y - y) ** 2;
        if (d < least) {
            least = d;
            best = key;
        }
    }
    return best;
}

/** `view` moved so that what was at the map point `was` and is now at `now` is where it was in the pane. */
export function keepInPlace(
    view: Viewport,
    was: { x: number; y: number },
    now: { x: number; y: number }
): Viewport {
    return { ...view, x: view.x - (now.x - was.x) * view.k, y: view.y - (now.y - was.y) * view.k };
}

/** `view` moved no further than brings the map's `box` into a pane of `room`; the same object when it is in it already. */
export function bringInto(view: Viewport, box: { x: number; y: number; w: number; h: number }, room: { w: number; h: number }): Viewport {
    const MARGIN = 12;
    const shift = (from: number, length: number, side: number) =>
        from < MARGIN ? MARGIN - from : from + length > side - MARGIN ? Math.max(MARGIN - from, side - MARGIN - from - length) : 0;
    const dx = shift(view.x + box.x * view.k, box.w * view.k, room.w);
    const dy = shift(view.y + box.y * view.k, box.h * view.k, room.h);
    return dx === 0 && dy === 0 ? view : { ...view, x: view.x + dx, y: view.y + dy };
}

/** Pixels a wheel "line" or "page" counts for, when a device reports its steps in them instead of pixels. */
const LINE_PIXELS = 16;
const PAGE_PIXELS = 400;

/**
 * The zoom factor of one wheel event. A mouse wheel steps in lines on some systems, which as raw numbers is a
 * tenth of a pixel step. (A wheel with Ctrl or Cmd is the pane zoom's, not the map's.)
 */
export function wheelFactor(e: { deltaY: number; deltaMode: number }): number {
    const pixels = e.deltaMode === 1 ? e.deltaY * LINE_PIXELS : e.deltaMode === 2 ? e.deltaY * PAGE_PIXELS : e.deltaY;
    return Math.exp(-pixels * 0.0015);
}

/**
 * The pointer's place in the map's own pixels. Inside a pane the person zoomed (the pane's own zoom is a CSS zoom)
 * the pointer's screen position and the map's pixels are not the same size, so the screen offset from the pane's
 * corner is divided by the ratio of the pane's drawn size to its own.
 */
export function localPoint(
    clientX: number,
    clientY: number,
    rect: { left: number; top: number; width: number; height: number },
    own: { w: number; h: number }
): { x: number; y: number } {
    const { sx, sy } = pointerScale(rect, own);
    return { x: (clientX - rect.left) / sx, y: (clientY - rect.top) / sy };
}

/**
 * How many of the screen's own pixels one of the map's is: the screen's scale, times the pane's zoom. The zoom is asked of
 * the element, not worked out from its sizes: `clientWidth` is rounded, and over a wide pane that is most of a pixel.
 */
export function screenPixels(el: Element): number {
    const zoom = (el as Element & { currentCSSZoom?: number }).currentCSSZoom ?? 1;
    return (globalThis.devicePixelRatio || 1) * zoom || 1;
}

/** `v`'s place to the nearest whole pixel of the screen, `per` of them to one of the map's. Its scale stays. */
export function onWholePixels(v: Viewport, per: number): Viewport {
    return { k: v.k, x: Math.round(v.x * per) / per, y: Math.round(v.y * per) / per };
}

/**
 * How many screen pixels one of the map's own pixels is: 1 in a pane at its normal zoom, the pane zoom in one the
 * person zoomed. A pointer's travel on screen is divided by this to be the map's travel.
 */
export function pointerScale(
    rect: { width: number; height: number },
    own: { w: number; h: number }
): { sx: number; sy: number } {
    return {
        sx: own.w > 0 && rect.width > 0 ? rect.width / own.w : 1,
        sy: own.h > 0 && rect.height > 0 ? rect.height / own.h : 1,
    };
}

/**
 * The view that shows a `width` by `height` map in the middle of a `w` by `h` pane: always the whole of it, as large as
 * the pane allows and no larger than `FIT_MAX_K`.
 */
export function fitView(width: number, height: number, w: number, h: number): Viewport {
    if (width <= 0 || height <= 0 || w <= 0 || h <= 0) return { x: FIT_MARGIN, y: FIT_MARGIN, k: 1 };
    const k = Math.min(FIT_MAX_K, Math.max(MIN_ZOOM, fitScale({ width, height }, { w, h })));
    return { k, x: (w - width * k) / 2, y: (h - height * k) / 2 };
}
