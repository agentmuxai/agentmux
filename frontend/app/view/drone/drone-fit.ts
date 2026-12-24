// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Framing the drawn graph in the canvas: the box the tiles cover, the view that fits it, and whether a view has let it
// slip past an edge. Pure, so the canvas and its tests share one rule.

export interface FitBox {
    minX: number;
    minY: number;
    maxX: number;
    maxY: number;
}

export interface FitView {
    x: number;
    y: number;
    zoom: number;
}

/** The air kept at each end of one side of a fitted canvas: 40 px, less in a small canvas so it does not eat the room. */
export function fitPad(side: number): number {
    return Math.min(40, Math.max(0, side) * 0.12);
}

/** The box covered by tiles of `tile` size at these top-left positions; null for none. */
export function boxOf(points: Array<{ x: number; y: number }>, tile: { width: number; height: number }): FitBox | null {
    if (points.length === 0) return null;
    const box: FitBox = { minX: Infinity, minY: Infinity, maxX: -Infinity, maxY: -Infinity };
    for (const p of points) {
        box.minX = Math.min(box.minX, p.x);
        box.minY = Math.min(box.minY, p.y);
        box.maxX = Math.max(box.maxX, p.x + tile.width);
        box.maxY = Math.max(box.maxY, p.y + tile.height);
    }
    return box;
}

/** The box covering bare points (an edge's bend points); null for none. */
export function pointsBox(points: Array<{ x: number; y: number }>): FitBox | null {
    if (points.length === 0) return null;
    const box: FitBox = { minX: Infinity, minY: Infinity, maxX: -Infinity, maxY: -Infinity };
    for (const p of points) {
        box.minX = Math.min(box.minX, p.x);
        box.minY = Math.min(box.minY, p.y);
        box.maxX = Math.max(box.maxX, p.x);
        box.maxY = Math.max(box.maxY, p.y);
    }
    return box;
}

/** The smallest box covering both of two boxes; either may be null. */
export function unionBox(a: FitBox | null, b: FitBox | null): FitBox | null {
    if (!a) return b;
    if (!b) return a;
    return {
        minX: Math.min(a.minX, b.minX),
        minY: Math.min(a.minY, b.minY),
        maxX: Math.max(a.maxX, b.maxX),
        maxY: Math.max(a.maxY, b.maxY),
    };
}

/** The view that centres `box` in a canvas of `canvas` size at the largest zoom `clamp` allows that shows it all. */
export function fitViewFor(box: FitBox, canvas: { w: number; h: number }, clamp: (zoom: number) => number): FitView {
    const w = box.maxX - box.minX || 1;
    const h = box.maxY - box.minY || 1;
    const zoom = clamp(Math.min((canvas.w - 2 * fitPad(canvas.w)) / w, (canvas.h - 2 * fitPad(canvas.h)) / h));
    return {
        zoom,
        x: canvas.w / 2 - (box.minX + w / 2) * zoom,
        y: canvas.h / 2 - (box.minY + h / 2) * zoom,
    };
}

/** Whether `box`, as `view` draws it, extends past the canvas's top or bottom edge (the graph continues there). */
export function boxBeyondEdges(
    box: FitBox,
    view: FitView,
    canvas: { w: number; h: number },
): { top: boolean; bottom: boolean } {
    return {
        top: box.minY * view.zoom + view.y < 0,
        bottom: box.maxY * view.zoom + view.y > canvas.h,
    };
}

/** Whether any part of `box`, as `view` draws it, lies beyond an edge of the canvas. */
export function boxOutsideView(box: FitBox, view: FitView, canvas: { w: number; h: number }): boolean {
    const left = box.minX * view.zoom + view.x;
    const top = box.minY * view.zoom + view.y;
    const right = box.maxX * view.zoom + view.x;
    const bottom = box.maxY * view.zoom + view.y;
    return left < 0 || top < 0 || right > canvas.w || bottom > canvas.h;
}
