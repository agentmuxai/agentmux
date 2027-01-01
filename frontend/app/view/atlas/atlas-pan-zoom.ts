// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The map's pan and zoom state for the Atlas pane. The whole map is in the pane, and follows the pane and the agents,
 * until the person pans or zooms it: from then on it stays where they put it, whoever comes or goes, and Refit or the
 * layout toggle takes it back. The wheel zooms about the pointer, the zoom buttons keep a map that still fits where the
 * fit put it and centre one that fills the pane, and a drag on the background pans. Zoomed in past the fitted view, the
 * map's gaps close up (`spread`), so the layout is a new one at each scale: a zoom keeps the node under the pointer, or
 * the map's centre, where it was.
 */

import { batch, createEffect, createMemo, createSignal, onCleanup, onMount, untrack, type Accessor } from "solid-js";
import { NODE_H, NODE_W, type PaneShape } from "./atlas-layout";
import {
    bringInto,
    fitView,
    gapSpread,
    keepInPlace,
    localPoint,
    nearestPlaced,
    pointerScale,
    screenPixels,
    wheelFactor,
    zoomAt,
    zoomCentered,
    type Viewport,
} from "./atlas-viewport";

/** What the pane needs from the map to fit it. */
interface MapSize {
    width: number;
    height: number;
    /** Where each node stands (its top left), for a zoom to keep the one under the pointer in place. */
    nodes?: ReadonlyMap<string, { x: number; y: number }>;
}

export interface AtlasPanZoom {
    view: Accessor<Viewport>;
    /** The view's scale by itself: a drag changes the view with every frame and never this, so what goes by the scale rests. */
    scale: Accessor<number>;
    /** How many of the screen's pixels one of the map's is (`screenPixels`), as last measured. */
    pixels: Accessor<number>;
    /** The pane's shape the layout is formed for: its size rounded, and slow to follow a resize. */
    shape: Accessor<PaneShape>;
    /** The share of its gaps the layout keeps: 1 in the fitted view, less once zoomed in past it. */
    spread: Accessor<number>;
    /** The person has panned or zoomed: the view is no longer the fitted one. */
    touched: Accessor<boolean>;
    /** They have zoomed in past the fitted view: the cards may say more. A drag alone never makes it so. */
    closer: Accessor<boolean>;
    /** A hand is on the map: a drag that has not ended, or a wheel that has only just stopped. */
    moving: Accessor<boolean>;
    /** The map is being dragged: from the first step to the release. */
    panning: Accessor<boolean>;
    /** Takes the pane's size as it is now for the layout, without waiting for a resize to settle. */
    measure: () => void;
    /** The element the pointer events are on. */
    setViewport: (el: HTMLDivElement) => void;
    fit: () => void;
    zoomBy: (factor: number) => void;
    /** Moves the map, when it must, so that the node `key` is in the pane and not under what covers `right` px of it. */
    reveal: (key: string, right: number) => void;
    onWheel: (e: WheelEvent) => void;
    onPointerDown: (e: PointerEvent) => void;
    onPointerMove: (e: PointerEvent) => void;
    onPointerUp: (e: PointerEvent) => void;
}

/** The size the layout is formed for is rounded to this, so a drag of a pixel or two changes nothing. */
const SHAPE_STEP = 16;
/** How long a resize must rest before the layout is formed again for it. */
const SHAPE_SETTLE_MS = 150;
/** How long after its last step a wheel still counts as a hand on the map. */
const WHEEL_REST_MS = 400;

/** A press on one of these is not on the map's background: it neither pans nor draws a selection box. */
export const NOT_BACKGROUND = ".atlas-node, .atlas-fold, .atlas-card";

/**
 * The room the map has in the pane's `viewport` as it is (`keepFree` px at the bottom are the notes'), and the shape the
 * layout is formed for: that size rounded, and slow to follow a resize.
 */
function usePaneMeasure(viewport: () => HTMLDivElement | undefined, keepFree: Accessor<number>, around: Accessor<unknown>) {
    const [paneSize, setPaneSize] = createSignal({ w: 0, h: 0 });
    const [shape, setShape] = createSignal<PaneShape>({ w: 0, h: 0 });
    const [pixels, setPixels] = createSignal(1);
    let settle: ReturnType<typeof setTimeout> | undefined;
    const settleShape = (w: number, h: number, now = false) => {
        const next = { w: Math.round(w / SHAPE_STEP) * SHAPE_STEP, h: Math.round(h / SHAPE_STEP) * SHAPE_STEP };
        if (settle) clearTimeout(settle);
        // The first measure forms the layout at once, so the first paint is fitted; a resize waits to settle.
        const take = () => setShape((cur) => (cur.w === next.w && cur.h === next.h ? cur : next));
        if (now || untrack(shape).w === 0) take();
        else settle = setTimeout(take, SHAPE_SETTLE_MS);
    };
    const measure = (now = false) => {
        const el = viewport();
        if (!el) return;
        setPixels(screenPixels(el));
        const [w, h] = [el.clientWidth, Math.max(0, el.clientHeight - untrack(keepFree))];
        setPaneSize((cur) => (cur.w === w && cur.h === h ? cur : { w, h }));
        settleShape(w, h, now);
    };
    onMount(() => {
        const el = viewport();
        if (!el) return;
        createEffect(() => {
            keepFree();
            around();
            // At once: this is not a pane being dragged to a size, but a row beside the map that came or went.
            measure(true);
        });
        const ro = typeof ResizeObserver === "function" ? new ResizeObserver(() => measure()) : null;
        ro?.observe(el);
        onCleanup(() => {
            ro?.disconnect();
            if (settle) clearTimeout(settle);
        });
    });
    // A window can come to another screen with its panes the size they were: a press looks again.
    const look = () => viewport() && setPixels(screenPixels(viewport()!));
    return { paneSize, shape, pixels, look, measure: () => measure(true) };
}

/** The view: fitted to the pane, and following it and the map, until the person has touched it. */
function useFittedView(size: Accessor<MapSize>, mode: Accessor<string>, paneSize: Accessor<PaneShape>) {
    const [view, setView] = createSignal<Viewport>({ x: 16, y: 16, k: 1 });
    const [touched, setTouched] = createSignal(false);
    /** The scale of the last fitted view: what a zoom in is measured from. */
    const [fitK, setFitK] = createSignal(1);
    const scale = createMemo(() => view().k);
    // The fitted view always has the full gaps, so the size it is fitted to does not depend on its own scale.
    const spread = createMemo(() => (touched() ? gapSpread(fitK(), scale()) : 1));

    const closer = createMemo(() => touched() && scale() > fitK() * 1.001);

    const fitNow = () => {
        const fitted = fitView(size().width, size().height, paneSize().w, paneSize().h);
        setFitK(fitted.k);
        setView(fitted);
    };
    const fit = () => {
        setTouched(false);
        fitNow();
    };
    createEffect(() => {
        if (!touched() && paneSize().w > 0) fitNow();
    });
    let lastMode = mode();
    createEffect(() => {
        if (mode() !== lastMode) {
            lastMode = mode();
            setTouched(false);
        }
    });
    return { view, scale, setView, touched, setTouched, closer, spread, fit };
}

/**
 * A drag's steps, at most one a frame: a mouse can report several times between two frames, and only the last of them is
 * ever seen. `flush` takes the last one at once, for the release.
 */
function useDragSteps(take: (at: { x: number; y: number }) => void) {
    let last: { x: number; y: number } | undefined;
    let frame: number | undefined;
    const flush = () => {
        if (frame !== undefined) cancelAnimationFrame(frame);
        frame = undefined;
        const at = last;
        last = undefined;
        if (at) take(at);
    };
    onCleanup(() => {
        last = undefined;
        flush();
    });
    const step = (x: number, y: number) => {
        last = { x, y };
        frame ??= requestAnimationFrame(flush);
    };
    return { step, flush };
}

/** A press on the background that pans the map while it is held. `onPress` runs as it starts (the card closes). */
function useDragPan(opts: {
    viewport: () => HTMLDivElement | undefined;
    view: Accessor<Viewport>;
    moveView: (next: Viewport) => void;
    onPress: () => void;
    setDragging: (on: boolean) => void;
}): Pick<AtlasPanZoom, "panning" | "onPointerDown" | "onPointerMove" | "onPointerUp"> {
    const { viewport, view } = opts;
    // The drag's start on screen and in the map, and the screen pixels one map pixel is (the pane zoom).
    let pan: { id: number; sx: number; sy: number; ox: number; oy: number; kx: number; ky: number } | null = null;
    const [panning, setPanning] = createSignal(false);
    const steps = useDragSteps((at) => {
        if (!pan) return;
        const next = { k: view().k, x: pan.ox + (at.x - pan.sx) / pan.kx, y: pan.oy + (at.y - pan.sy) / pan.ky };
        batch(() => {
            setPanning(true);
            opts.moveView(next);
        });
    });
    return {
        panning,
        onPointerDown: (e) => {
            const el = viewport();
            if (!el || e.button !== 0 || (e.target as HTMLElement).closest(NOT_BACKGROUND)) return;
            const { sx: kx, sy: ky } = pointerScale(el.getBoundingClientRect(), { w: el.clientWidth, h: el.clientHeight });
            pan = { id: e.pointerId, sx: e.clientX, sy: e.clientY, ox: view().x, oy: view().y, kx, ky };
            opts.setDragging(true);
            el.setPointerCapture(e.pointerId);
            opts.onPress();
        },
        onPointerMove: (e) => {
            if (pan && e.pointerId === pan.id) steps.step(e.clientX, e.clientY);
        },
        onPointerUp: (e) => {
            if (pan?.id !== e.pointerId) return;
            steps.flush();
            pan = null;
            setPanning(false);
            opts.setDragging(false);
        },
    };
}

/** Whether a hand is on the map: a drag, or a wheel that has only just stopped. */
function useHandOnMap() {
    const [dragging, setDragging] = createSignal(false);
    const [wheeling, setWheeling] = createSignal(false);
    let rest: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => clearTimeout(rest));
    const wheeled = () => {
        setWheeling(true);
        clearTimeout(rest);
        rest = setTimeout(() => setWheeling(false), WHEEL_REST_MS);
    };
    return { moving: () => dragging() || wheeling(), setDragging, wheeled };
}

/**
 * `size` is the map's size, `mode` the layout shown (a change of layout is a new picture: it fits again),
 * `onBackgroundPress` runs when a press starts a pan (the card closes), and `keepFree` is the height at the pane's bottom
 * that the fitted map leaves to the notes there. `around` changes when a row over the map folds or opens.
 */
export function useAtlasPanZoom(
    size: Accessor<MapSize>,
    mode: Accessor<string>,
    onBackgroundPress: () => void,
    keepFree: Accessor<number> = () => 0,
    around: Accessor<unknown> = () => null
): AtlasPanZoom {
    let viewport: HTMLDivElement | undefined;
    const { paneSize, shape, pixels, look, measure } = usePaneMeasure(() => viewport, keepFree, around);
    const { view, scale, setView, touched, setTouched, closer, spread, fit } = useFittedView(size, mode, paneSize);

    /** A zoom is changing the layout itself and keeps its own place. */
    let zooming = false;
    const moveView = (next: Viewport) => {
        zooming = true;
        setTouched(true);
        setView(next);
        zooming = false;
    };
    // Agents that come or go change the map under a view the person has set: the card nearest the middle of the pane stays put.
    createEffect<MapSize["nodes"]>((before) => {
        const nodes = size().nodes;
        if (before && nodes && before !== nodes && !zooming && untrack(touched)) {
            const v = untrack(view);
            const both = new Map([...before].filter(([key]) => nodes.has(key)));
            const { w, h } = untrack(paneSize);
            const key = nearestPlaced(both, (w / 2 - v.x) / v.k - NODE_W / 2, (h / 2 - v.y) / v.k - NODE_H / 2);
            if (key) setView(keepInPlace(v, before.get(key)!, nodes.get(key)!));
        }
        return nodes;
    });
    const { moving, setDragging, wheeled } = useHandOnMap();
    /** A zoom to `next` that keeps the node nearest the map point `at` where it was, though the gaps closed or opened. */
    const zoomKeeping = (next: Viewport, at: { x: number; y: number }) => {
        const before = size().nodes;
        const key = before && nearestPlaced(before, at.x - NODE_W / 2, at.y - NODE_H / 2);
        const was = key ? before!.get(key) : undefined;
        moveView(next);
        const now = key ? size().nodes?.get(key) : undefined;
        if (was && now && (was.x !== now.x || was.y !== now.y)) setView(keepInPlace(view(), was, now));
    };
    const centred = (factor: number) =>
        zoomCentered(view(), factor, size().width, size().height, paneSize().w, paneSize().h);
    const { panning, ...drag } = useDragPan({ viewport: () => viewport, view, moveView, onPress: () => (look(), onBackgroundPress()), setDragging });
    return {
        view,
        scale,
        pixels,
        shape,
        spread,
        touched,
        closer,
        moving,
        panning,
        measure,
        setViewport: (el) => (viewport = el),
        fit,
        zoomBy: (factor) => {
            moveView(centred(factor));
            // The map is a new size at the new scale (its gaps closed or opened): centred again, as it now is.
            setView(centred(1));
        },
        reveal: (key, right) => {
            const at = size().nodes?.get(key);
            if (!at) return;
            const { w, h } = paneSize();
            // In a narrow pane what covers it takes the whole width, and there is no clear side to move to.
            const room = { w: w > right * 2 ? w - right : w, h };
            const next = bringInto(view(), { x: at.x, y: at.y, w: NODE_W, h: NODE_H }, room);
            if (next !== view()) moveView(next);
        },
        onWheel: (e) => {
            // Ctrl or Cmd with the wheel is the pane zoom (the window's handler steps it), not the map's.
            if (e.ctrlKey || e.metaKey) return;
            e.preventDefault();
            wheeled();
            const at = localPoint(e.clientX, e.clientY, viewport!.getBoundingClientRect(), {
                w: viewport!.clientWidth,
                h: viewport!.clientHeight,
            });
            const v = view();
            zoomKeeping(zoomAt(v, at.x, at.y, wheelFactor(e)), { x: (at.x - v.x) / v.k, y: (at.y - v.y) / v.k });
        },
        ...drag,
    };
}
