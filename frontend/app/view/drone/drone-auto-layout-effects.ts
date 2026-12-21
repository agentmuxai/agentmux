// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The canvas's Auto-layout wiring and view framing: the pure fit math's state helpers and
// the effects that ask the layout worker for derived positions and frame a fresh layout.
// Kept beside (not inside) the canvas component so the view file stays within its size gate.

import { createEffect, untrack } from "solid-js";

import { displayPos, TILE_H, TILE_W } from "./drone-canvas-helpers";
import { boxOf, boxOutsideView, fitViewFor } from "./drone-fit";
import { columnsFor } from "./drone-layout";
import type { DroneViewModel } from "./drone-model";

export const ZMIN = 0.2,
    ZMAX = 2.5;
export const clampZoom = (z: number) => Math.min(ZMAX, Math.max(ZMIN, z));

/** The canvas state the fit helpers and the Auto-layout effects need. */
export interface CanvasFitState {
    m: DroneViewModel;
    el: HTMLDivElement;
}

/** The box the drawn tiles cover: in Auto the derived positions, in Manual the stored ones. */
function drawnBox(s: CanvasFitState) {
    return boxOf(s.m.draftAtom().graph.nodes.map((n) => displayPos(s.m, n)), { width: TILE_W, height: TILE_H });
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
 * graph's shape, or the wrap width's column count changes — quantized by column count, so a
 * resize inside the same count asks nothing (the worker also supersedes stale asks);
 * hysteresis and animation land with the live-reflow step. And fit the view once a fresh
 * layout for a new structure (or a switch into Auto) lands.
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

export const setupAutoLayoutEffects = (s: CanvasFitState): void => {
    const m = s.m;
    let lastLayoutKey = "";
    let prevStructureKey = "";
    let prevMode = m.layoutModeAtom();
    // The structure a fresh derived layout should fit the view to, once it lands. Keyed by
    // structure (not a consumed flag) so effect ordering cannot lose it: the fit runs when
    // derived positions are present for exactly this structure, whenever that happens.
    let fitForStructureKey = "";
    createEffect(() => {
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
            lastLayoutKey = "";
            prevMode = mode;
            fitForStructureKey = "";
            return;
        }
        if (graph.nodes.length === 0 || size.w <= 0) return;
        const wrapWidth = size.w;
        const cols = columnsFor(wrapWidth, TILE_W);
        const key = `${mode}|${cols}|${structureKey}`;
        if (key === lastLayoutKey) return;
        lastLayoutKey = key;
        // Fit once the layout for a new structure (or a fresh switch into Auto) lands:
        // the engine's rows can overshoot the wrap width by its left offset, so without
        // a fit the last tile of each row sits clipped past the edge. A pure resize
        // requantize (same structure, new column count) does not refit — the person's
        // pan/zoom stands (anchoring proper lands with the live-reflow step).
        if (structureKey !== prevStructureKey || prevMode !== "auto") fitForStructureKey = structureKey;
        prevStructureKey = structureKey;
        prevMode = mode;
        m.requestAutoLayout(wrapWidth, { width: TILE_W, height: TILE_H });
    });
    createEffect(() => {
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
        if (fitForStructureKey && currentKey !== fitForStructureKey) return;
        // A layout that lands with tiles past an edge (steps added live, a pane narrowed to fewer columns) is framed
        // again; one that lands inside the view leaves the person's pan and zoom alone.
        if (!fitForStructureKey && !untrack(() => layoutOutsideView(s))) return;
        fitForStructureKey = "";
        fitView(s);
    });
    // A pane narrowed (or zoomed) so the tiles now reach past an edge, with the column count unchanged: no new layout
    // lands, so the effect above never runs. Frame the same layout again. A canvas that still holds the tiles keeps the
    // person's pan and zoom. Fit-view moves the view only, never the canvas's size, so this cannot loop.
    createEffect(() => {
        const size = m.canvasSizeAtom();
        if (m.layoutModeAtom() !== "auto" || !m.derivedPositionsAtom() || size.w <= 0 || size.h <= 0) return;
        untrack(() => {
            if (layoutOutsideView(s)) fitView(s);
        });
    });
};
