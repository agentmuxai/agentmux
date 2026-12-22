// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The canvas's Auto-layout wiring and view framing: the pure fit math's state helpers and
// the effects that ask the layout worker for derived positions and frame a fresh layout.
// Kept beside (not inside) the canvas component so the view file stays within its size gate.

import { createEffect, untrack } from "solid-js";

import { displayPos, edgeDrawPoints, loopEdgeLanes, lowestTileBottom, TILE_H, TILE_W } from "./drone-canvas-helpers";
import { boxOf, boxOutsideView, fitViewFor, pointsBox, unionBox } from "./drone-fit";
import { columnsFor, columnsForCanvas, columnsWithHysteresis, wrapWidthWithinColumns, type LayoutPoint } from "./drone-layout";
import type { DroneLayoutMode, DroneViewModel } from "./drone-model";

export const ZMIN = 0.2,
    ZMAX = 2.5;
export const clampZoom = (z: number) => Math.min(ZMAX, Math.max(ZMIN, z));

/** The canvas state the fit helpers and the Auto-layout effects need. */
export interface CanvasFitState {
    m: DroneViewModel;
    el: HTMLDivElement;
}

/**
 * The box the drawn graph covers: in Auto the derived positions, in Manual the stored
 * ones, plus the extents of the edges as drawn — a settled Auto layout's bends run in
 * the gutter between rows past the tiles, and a loop edge's arc drops below its tiles,
 * so framing the tiles alone would leave those wires clipped at the canvas edge.
 * Bend extents count only once settled (mid-glide the wires follow the moving tiles).
 */
function drawnBox(s: CanvasFitState) {
    const m = s.m;
    const graph = m.draftAtom().graph;
    const drawnPos = new Map(graph.nodes.map((n) => [n.id, displayPos(m, n)] as const));
    let box = boxOf([...drawnPos.values()], { width: TILE_W, height: TILE_H });
    const settled = untrack(() => m.layoutModeAtom() === "auto" && !m.animatedPositionsAtom());
    const bends = settled ? untrack(() => m.derivedBendsAtom()) : null;
    const lanes = loopEdgeLanes(graph);
    if (box && (bends || lanes.size > 0)) {
        const byId = new Map(graph.nodes.map((n) => [n.id, n] as const));
        const drawingBottomY = lowestTileBottom([...drawnPos.values()], TILE_H);
        const points: LayoutPoint[] = [];
        for (const e of graph.edges) {
            const src = byId.get(e.source);
            const dst = byId.get(e.target);
            if (!src || !dst) continue;
            const drawn = edgeDrawPoints(e, src, dst, drawnPos.get(src.id)!, drawnPos.get(dst.id)!, {
                bends: bends?.[e.id],
                lane: lanes.get(e.id),
                drawingBottomY,
            });
            if (drawn) points.push(...drawn);
        }
        box = unionBox(box, pointsBox(points));
    }
    return box;
}

export function fitView(s: CanvasFitState): void {
    const { m } = s;
    const box = drawnBox(s);
    if (!box) {
        m.setViewport({ x: 0, y: 0, zoom: 1 });
        return;
    }
    const rect = s.el.getBoundingClientRect();
    m.setViewport(fitViewFor(box, { w: rect.width, h: rect.height }, clampZoom));
}

/**
 * The canvas's Auto-layout wiring: ask the worker for derived positions when the mode, the
 * graph's shape, or the wrap width's column count changes — quantized by column count with
 * hysteresis (a scrollbar appearing at the threshold cannot flap the count), so a resize
 * inside the same count asks nothing (the worker also supersedes stale asks). And fit the
 * view once a fresh layout for a new structure (or a switch into Auto) lands; a pure resize
 * re-flow instead anchors the selected node at its screen position.
 *
 * The wrap width is the pane's pixel width alone — deliberately NOT divided by the graph
 * zoom. Fit-view sets that zoom from the laid-out bounds, so feeding it back into the wrap
 * width loops: fit shrinks the zoom, the wrap widens, more tiles fit per row, fit shrinks
 * again, until a long chain collapses into the single-row sliver Auto exists to prevent
 * (seen at 200% in a wide, short pane). Graph zoom (fit, pan, wheel) therefore never
 * triggers a relayout; pane resizes and pane zoom-change-driven width changes still
 * requantize by column count.
 */
/** Whether the drawn tiles reach past an edge of the canvas as it is panned and zoomed now. */
const layoutOutsideView = (s: CanvasFitState): boolean => {
    const box = drawnBox(s);
    const size = s.m.canvasSizeAtom();
    return box !== null && size.w > 0 && size.h > 0 && boxOutsideView(box, s.m.viewportAtom(), size);
};

/** The wiring's memory across effect runs (plain closure state, not signals). */
interface AutoLayoutWiring {
    lastLayoutKey: string;
    prevStructureKey: string;
    prevMode: DroneLayoutMode;
    /** The structure a fresh derived layout should fit the view to, once it lands. Keyed by
     * structure (not a consumed flag) so effect ordering cannot lose it: the fit runs when
     * derived positions are present for exactly this structure, whenever that happens. */
    fitForStructureKey: string;
    /** The column count the held layout wraps to. */
    appliedCols: number;
    /** Across a resize re-flow, the node to anchor: its drawn position before the re-flow. */
    anchorPending: { id: string; from: LayoutPoint } | null;
    /** While that re-flow glides, the node whose screen position the viewport tracks frame by
     * frame from `base` (the viewport when the glide started). `gestures` is the model's
     * viewport-gesture counter when the glide started: a pan/zoom by the person (the counter
     * moves) ends the tracking, a programmatic refit (it does not) does not.
     * Null when settled, snapping, or interrupted. */
    anchorGlide: {
        id: string;
        from: LayoutPoint;
        base: { x: number; y: number; zoom: number };
        gestures: number;
    } | null;
    /** Set when the anchor finalizer handled a settle (shift + possible reframe-with-anchor);
     * the settle effect then stands down for that landing instead of re-fitting over it. */
    anchorSettled: boolean;
}

/** The selected node's drawn position to anchor across a resize re-flow, if it has one. */
function anchorCandidate(m: DroneViewModel): { id: string; from: LayoutPoint } | null {
    const selectedId = m.selectedAtom();
    if (!selectedId) return null;
    const drawn = untrack(() => m.animatedPositionsAtom()?.[selectedId] ?? m.derivedPositionsAtom()?.[selectedId]);
    return drawn ? { id: selectedId, from: drawn } : null;
}

/** Ask the worker when the mode, the graph's shape, or the held column count changes. */
function askForLayout(s: CanvasFitState, w: AutoLayoutWiring): void {
    const m = s.m;
    const mode = m.layoutModeAtom();
    const opening = m.layoutOpeningAtom();
    const graph = m.draftAtom().graph;
    const nodeIds = graph.nodes.map((n) => n.id).join(",");
    const edgeIds = graph.edges.map((e) => `${e.id}:${e.source}>${e.target}`).join(",");
    const size = m.canvasSizeAtom();
    // The opening generation separates two graphs that share ids and topology (made from
    // the same template, or the same drone opened again): the new opening still asks for
    // a layout and fits when it lands.
    const structureKey = `${opening}|${nodeIds}|${edgeIds}`;
    if (mode !== "auto") {
        w.lastLayoutKey = "";
        w.prevMode = mode;
        w.fitForStructureKey = "";
        w.appliedCols = 0;
        w.anchorPending = null;
        w.anchorGlide = null;
        return;
    }
    if (graph.nodes.length === 0 || size.w <= 0) return;
    const wrapWidth = size.w;
    const structureChanged = structureKey !== w.prevStructureKey || w.prevMode !== "auto";
    // Hysteresis holds the count across a threshold the width only just crossed; a new
    // structure takes the count the width plainly gives.
    const widthCols =
        w.appliedCols === 0 || structureChanged ? columnsFor(wrapWidth, TILE_W) : columnsWithHysteresis(wrapWidth, w.appliedCols, TILE_W);
    w.appliedCols = widthCols;
    // A short canvas (its floor, reached whenever the wrapped trigger strip eats the pane
    // height) cannot show a tall one-column drawing even at the minimum zoom: raise the
    // count while the drawing is too tall, width permitting. The raised count is not
    // stored in appliedCols — hysteresis stays about width thresholds, and the height
    // raise follows the canvas height each ask.
    const cols =
        size.h > 0
            ? columnsForCanvas({
                  nodeCount: graph.nodes.length,
                  widthCols,
                  canvasWidth: size.w,
                  canvasHeight: size.h,
                  tileWidth: TILE_W,
                  tileHeight: TILE_H,
                  minZoom: ZMIN,
              })
            : widthCols;
    const key = `${mode}|${cols}|${structureKey}`;
    if (key === w.lastLayoutKey) return;
    w.lastLayoutKey = key;
    // Fit once the layout for a new structure (or a fresh switch into Auto) lands:
    // the engine's rows can overshoot the wrap width by its left offset, so without
    // a fit the last tile of each row sits clipped past the edge. A pure resize
    // requantize (same structure, new column count) does not refit — the person's
    // pan/zoom stands and the selected node is anchored instead (below).
    if (structureChanged) {
        w.fitForStructureKey = structureKey;
        w.anchorPending = null;
        w.anchorGlide = null;
    } else {
        w.anchorPending = anchorCandidate(m);
    }
    w.prevStructureKey = structureKey;
    w.prevMode = mode;
    // Ask at a width inside the held count's band, so the engine wraps to the count
    // hysteresis chose, not the one the unclamped width plainly gives.
    m.requestAutoLayout(wrapWidthWithinColumns(wrapWidth, cols, TILE_W), { width: TILE_W, height: TILE_H });
}

/** Frame a landed layout (new structure), anchor it (resize re-flow), or leave the view alone. */
function landDerivedLayout(s: CanvasFitState, w: AutoLayoutWiring): void {
    const m = s.m;
    // Read both signals before any guard: short-circuiting past them leaves this effect
    // subscribed to nothing (plain variables are not tracked) and it never runs again —
    // which is why Manual -> Auto switches in an already-mounted canvas did not fit,
    // while opening in Auto (where the layout effect set the flag first) did.
    const derived = m.derivedPositionsAtom();
    const mode = m.layoutModeAtom();
    const opening = m.layoutOpeningAtom();
    if (!derived || mode !== "auto") return;
    const graph = untrack(() => m.draftAtom().graph);
    const currentKey = `${opening}|${graph.nodes.map((n) => n.id).join(",")}|${graph.edges.map((e) => `${e.id}:${e.source}>${e.target}`).join(",")}`;
    if (w.fitForStructureKey && currentKey !== w.fitForStructureKey) return;
    if (w.fitForStructureKey) {
        w.fitForStructureKey = "";
        w.anchorPending = null;
        w.anchorGlide = null;
        fitView(s);
        return;
    }
    if (w.anchorPending) {
        // A resize re-flow landed: keep the anchored node at its screen position
        // (screen = x + flow * zoom). Snapping: shift the viewport by the node's full
        // move now. Gliding: the tracking effect below shifts frame by frame instead —
        // shifting up front would throw the node to the far side and slide it back.
        const anchor = w.anchorPending;
        w.anchorPending = null;
        const to = derived[anchor.id];
        // A selection change since the ask drops the anchor: the person is looking at something else now.
        if (!to || untrack(() => m.selectedAtom()) !== anchor.id) {
            w.anchorGlide = null;
            return;
        }
        const animated = untrack(() => m.animatedPositionsAtom());
        if (animated) {
            // Recapture `from` from where the node is drawn right now, not where it was drawn when
            // the layout was asked for: a superseded glide kept moving it (and the viewport tracked
            // that), so the ask-time position would count the offset twice and jump on screen.
            const base = untrack(() => m.viewportAtom());
            w.anchorGlide = { id: anchor.id, from: animated[anchor.id] ?? anchor.from, base, gestures: untrack(() => m.viewportGestureAtom()) };
        } else {
            w.anchorGlide = null;
            const v = m.viewportAtom();
            m.setViewport({ x: v.x + (anchor.from.x - to.x) * v.zoom, y: v.y + (anchor.from.y - to.y) * v.zoom });
            if (untrack(() => layoutOutsideView(s))) fitView(s);
        }
        return;
    }
    // A layout that lands with tiles past an edge (steps added live, a pane narrowed to fewer columns) is framed
    // again; one that lands inside the view leaves the person's pan and zoom alone.
    if (!untrack(() => layoutOutsideView(s))) return;
    fitView(s);
}

/**
 * While an anchored re-flow glides, keep the viewport tracking the anchor node's animated
 * position, so the node never leaves its screen spot. When the glide settles (or is
 * cancelled), land the viewport on the derived position's shift. Subscribes only to the
 * animated positions; the viewport itself is read untracked from the glide's base.
 */
function trackAnchorGlide(s: CanvasFitState, w: AutoLayoutWiring): void {
    const animated = s.m.animatedPositionsAtom();
    const glide = w.anchorGlide;
    if (!glide) return;
    // The person panned or zoomed since the glide started: their camera wins. Stop tracking
    // (the tiles keep gliding) and stand the settle effect down for this landing, so it does
    // not refit over the person's view when the glide settles. A refit these effects applied
    // themselves (the size/settle effects) does not bump the counter and does not end the
    // tracking — comparing viewports cannot tell the two apart, and at a supersede timed
    // with a refit that false alarm dropped the tracking and lost the settle shift.
    if (untrack(() => s.m.viewportGestureAtom()) !== glide.gestures) {
        w.anchorGlide = null;
        w.anchorSettled = true;
        return;
    }
    const shift = (pos: LayoutPoint): void => {
        s.m.setViewport({
            x: glide.base.x + (glide.from.x - pos.x) * glide.base.zoom,
            y: glide.base.y + (glide.from.y - pos.y) * glide.base.zoom,
            zoom: glide.base.zoom,
        });
    };
    if (!animated) {
        w.anchorGlide = null;
        w.anchorSettled = true;
        if (untrack(() => s.m.layoutModeAtom()) !== "auto") return;
        const to = untrack(() => s.m.derivedPositionsAtom())?.[glide.id];
        if (!to) return;
        shift(to);
        if (untrack(() => layoutOutsideView(s))) {
            fitView(s);
            // Fitting moved the camera (zoom included); put the anchor back on the screen spot
            // the glide held it at, so the reframe does not throw the selected node across.
            const vf = untrack(() => s.m.viewportAtom());
            s.m.setViewport({
                x: glide.base.x + glide.from.x * glide.base.zoom - to.x * vf.zoom,
                y: glide.base.y + glide.from.y * glide.base.zoom - to.y * vf.zoom,
                zoom: vf.zoom,
            });
        }
        return;
    }
    const pos = animated[glide.id];
    if (pos) shift(pos);
}

export const setupAutoLayoutEffects = (s: CanvasFitState): void => {
    const w: AutoLayoutWiring = {
        lastLayoutKey: "",
        prevStructureKey: "",
        prevMode: s.m.layoutModeAtom(),
        fitForStructureKey: "",
        appliedCols: 0,
        anchorPending: null,
        anchorGlide: null,
        anchorSettled: false,
    };
    createEffect(() => askForLayout(s, w));
    createEffect(() => landDerivedLayout(s, w));
    createEffect(() => trackAnchorGlide(s, w));
    // A glide settles: the landing check ran against the old layout's drawn tiles, so a re-flow
    // that lands tiles past an edge (a narrower pane's taller layout) is framed only now, once
    // the drawn positions are the derived ones. Snaps pass through here too, harmlessly: the
    // landing check already fitted, and fitting again to the same view changes nothing.
    createEffect(() => {
        if (s.m.animatedPositionsAtom()) return;
        if (w.anchorSettled) {
            w.anchorSettled = false;
            return;
        }
        untrack(() => {
            if (s.m.layoutModeAtom() !== "auto" || !s.m.derivedPositionsAtom()) return;
            if (layoutOutsideView(s)) fitView(s);
        });
    });
    // A pane narrowed so the tiles now reach past an edge, with the column count unchanged: no new layout
    // lands, so the landing effect above never runs. Frame the same layout again. A canvas that still holds the tiles keeps the
    // person's pan and zoom, and a pane whose area grew never refits (more room cannot push tiles out;
    // a zoomed-in view is past the edges by the person's choice — a widen that costs a few px of height
    // to a reflowing header still grew). Fit-view moves the view only, never the canvas's size, so this
    // cannot loop.
    let prevCanvasSize: { w: number; h: number } | null = null;
    createEffect(() => {
        const m = s.m;
        const size = m.canvasSizeAtom();
        const shrank = prevCanvasSize !== null && size.w * size.h < prevCanvasSize.w * prevCanvasSize.h;
        prevCanvasSize = size;
        if (!shrank) return;
        if (m.layoutModeAtom() !== "auto" || !m.derivedPositionsAtom() || size.w <= 0 || size.h <= 0) return;
        untrack(() => {
            if (layoutOutsideView(s)) fitView(s);
        });
    });
};
