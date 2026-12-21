// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Atlas map laid out by the shared wrapping engine (drone-layout.ts `layoutGraph`, the engine the
 * Drone canvas and the Factory use): the map fills the pane's shape — wide or tall — instead of being
 * packed by the fixed rules in atlas-layout.ts. Leads stand above their reports (the engine's DOWN
 * direction); a host's agents stay together in machine mode (one engine ask per region, the regions
 * then shelf-packed by atlas-layout.ts's own packer and picker, as the synchronous layout packs them),
 * and the By seat picture is one ask over the whole map. Further-lead lines place nothing, exactly as
 * before: only a primary lead's line is an engine edge.
 *
 * The synchronous layouts in atlas-layout.ts stand until the worker answers, when it fails, and while
 * the person has zoomed in past the fitted view (their spread layout, which no card may leave its row
 * under). The asks are superseded per scope by the runner, so a resize drag asks often and only the
 * newest answer lands; the pane shape already settles (atlas-pan-zoom.ts) before an ask is made.
 */

import {
    columnsWithHysteresis,
    wrapWidthWithinColumns,
    type LayoutGraphInput,
    type LayoutGraphResult,
} from "../drone/drone-layout";
import { layoutGraphInWorker } from "../drone/drone-layout-runner";
import type { AtlasEdge, AtlasGraph } from "./atlas-graph";
import {
    gapsAt,
    pickBest,
    shelfPack,
    wrapWidths,
    GAP_X,
    GAP_Y,
    NODE_H,
    NODE_W,
    type AtlasLayout,
    type NodeHeights,
    type PaneShape,
    type Placed,
    type RegionLayout,
    type Slot,
} from "./atlas-layout";
import type { AtlasLayoutMode } from "./atlas-layout-mode";
import { createEffect, createSignal, type Accessor } from "solid-js";

/** The tile height the engine lays out at: the tallest node's, so a node listing its tasks keeps its room. */
export function engineTileHeight(heights: NodeHeights): number {
    let h = NODE_H;
    for (const v of heights.values()) h = Math.max(h, v);
    return h;
}

/** The engine's edges for `edges`, with ids its bends can be read back by (the map is re-read on each ask). */
function engineEdges(edges: readonly AtlasEdge[]): LayoutGraphInput["edges"] {
    return edges.map((e, i) => ({ id: `atlas-${i}`, source: e.from, target: e.to }));
}

/**
 * The reports not standing in the band directly under their lead's: a report wrapped onto a later band,
 * and one the engine flowed into its lead's own band on a wide drawing (the row segment, left to right).
 * Only their lines take the wrapped route (atlas-edge-path.ts: along the gap under the lead's row, down
 * the gap left of the report's column, into its left side), so no line runs along a row behind its cards.
 */
function wrappedOf(result: LayoutGraphResult, edges: readonly AtlasEdge[]): Map<string, string> {
    const wrapped = new Map<string, string>();
    for (const e of edges) {
        const from = result.bands[e.from];
        const to = result.bands[e.to];
        if (from !== undefined && to !== undefined && to !== from + 1) wrapped.set(e.to, e.from);
    }
    return wrapped;
}

/** A node's place from an engine position: its own height kept only when it is not the usual one. */
function placedAt(x: number, y: number, heights: NodeHeights, key: string): Placed {
    const h = heights.get(key);
    return h === undefined || h === NODE_H ? { x, y } : { x, y, h };
}

/**
 * One region as the engine placed it, at positions relative to its top left, and the size its nodes need.
 * The engine's own margin comes off: shelfPack adds the map's pad around the regions.
 */
export function engineRegionLayout(result: LayoutGraphResult, edges: readonly AtlasEdge[], heights: NodeHeights): RegionLayout {
    const nodes = new Map<string, Placed>();
    let minX = Number.POSITIVE_INFINITY;
    let minY = Number.POSITIVE_INFINITY;
    for (const p of Object.values(result.positions)) {
        minX = Math.min(minX, p.x);
        minY = Math.min(minY, p.y);
    }
    if (!Number.isFinite(minX)) return { nodes, w: 0, h: 0, wrapped: new Map() };
    let w = 0;
    let h = 0;
    for (const [key, p] of Object.entries(result.positions)) {
        const mine = placedAt(p.x - minX, p.y - minY, heights, key);
        nodes.set(key, mine);
        w = Math.max(w, mine.x + NODE_W);
        h = Math.max(h, mine.y + (mine.h ?? NODE_H));
    }
    return { nodes, w, h, wrapped: wrappedOf(result, edges) };
}

/** The By seat picture as the engine placed the whole map: one picture, the pad round it. */
export function engineSeatLayout(result: LayoutGraphResult, edges: readonly AtlasEdge[], heights: NodeHeights): AtlasLayout {
    const gaps = gapsAt(1);
    const inner = engineRegionLayout(result, edges, heights);
    const nodes = new Map<string, Placed>();
    for (const [key, p] of inner.nodes) nodes.set(key, { ...p, x: gaps.pad + p.x, y: gaps.pad + p.y });
    if (nodes.size === 0) return { regions: [], nodes, width: 0, height: 0, wrapped: new Map(), gaps };
    return { regions: [], nodes, width: inner.w + gaps.pad * 2, height: inner.h + gaps.pad * 2, wrapped: inner.wrapped, gaps };
}

/** The edges with both ends inside `keys`: a line to a lead on another host places nothing in this region. */
function intraEdges(graph: AtlasGraph, keys: ReadonlySet<string>): AtlasEdge[] {
    return graph.edges.filter((e) => keys.has(e.from) && keys.has(e.to));
}

/**
 * The machine picture from one engine result per region: each region keeps its agents together (its own
 * ask, over its own internal lines), and the regions are packed into rows for the pane's shape and the
 * best-fitting packing picked, by atlas-layout.ts's packer and picker — the same choice the synchronous
 * layout makes over its own regions.
 */
export function engineMachineLayout(
    graph: AtlasGraph,
    byRegion: ReadonlyMap<string, LayoutGraphResult>,
    shape: PaneShape,
    heights: NodeHeights
): AtlasLayout {
    const slots: Slot[] = graph.regions.map((r) => {
        const keys = [...r.shown, ...r.orphans].map((n) => n.key);
        const result = byRegion.get(r.key);
        const inner: RegionLayout = result
            ? engineRegionLayout(result, intraEdges(graph, new Set(keys)), heights)
            : { nodes: new Map(), w: 0, h: 0, wrapped: new Map() };
        return keys.length === 0 ? { key: r.key, inner, w: 0, h: 0 } : { key: r.key, inner, w: inner.w, h: inner.h };
    });
    if (slots.length === 0) return shelfPack(slots, 0);
    const candidates = wrapWidths(slots).map((wrapW) => shelfPack(slots, wrapW));
    return pickBest(candidates, shape);
}

/**
 * Every node's height in one string, sorted by key: the heights a standing layout drew its nodes at.
 * A node that is not the tallest gaining a task line changes nothing the engine positions, but the
 * standing layout's own heights go stale, so the map must be laid out again (the positions come back
 * the same; only the heights the layout carries are new).
 */
export function heightsDigest(heights: NodeHeights): string {
    return [...heights.entries()]
        .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
        .map(([k, v]) => `${k}:${v}`)
        .join(",");
}

/** Every key the seat picture lays out, in the order the synchronous one lays them. */
function seatKeys(graph: AtlasGraph): string[] {
    return graph.regions.flatMap((r) => [...r.shown, ...r.orphans].map((n) => n.key));
}

/**
 * The map as the engine lays it for the pane's shape, or null while no engine answer stands for the
 * shape now asked: the caller draws the synchronous layout then. `refit` is bumped by the Refit button
 * to lay the map out again now, columns held by nothing.
 */
export function useAtlasEngineLayout(opts: {
    graph: Accessor<AtlasGraph>;
    mode: Accessor<AtlasLayoutMode>;
    shape: Accessor<PaneShape>;
    heights: Accessor<NodeHeights>;
    /** Names this pane's asks (`atlas:<block id>`), so panes never answer each other's asks. */
    scope: string;
    refit: Accessor<number>;
}): Accessor<AtlasLayout | null> {
    const [laid, setLaid] = createSignal<AtlasLayout | null>(null);
    let asked = "";
    let storedLayoutKey = "";
    let heldCols = 0;
    let lastRefit = opts.refit();
    createEffect(() => {
        const graph = opts.graph();
        const shape = opts.shape();
        const heights = opts.heights();
        const mode = opts.mode();
        const refit = opts.refit();
        if (refit !== lastRefit) {
            lastRefit = refit;
            heldCols = 0;
        }
        if (shape.w <= 0 || shape.h <= 0) return;
        const tileH = engineTileHeight(heights);
        heldCols = columnsWithHysteresis(shape.w, heldCols, NODE_W, GAP_X);
        const wrapWidth = wrapWidthWithinColumns(shape.w, heldCols, NODE_W, GAP_X);
        const seat = mode === "seat";
        const keys = seat ? seatKeys(graph) : graph.regions.flatMap((r) => [...r.shown.map((a) => a.key), ...r.orphans.map((o) => o.key)]);
        if (keys.length === 0) return;
        // The position-defining part of the ask, and the whole signature with the heights the standing
        // layout drew at and the refit count: a heights-only change re-asks (new heights to draw at)
        // but the standing layout's positions are still this map's, so it stands until the answer.
        const layoutKey = [mode, shape.w, shape.h, tileH, heldCols, keys.join(","), graph.edges.map((e) => `${e.from}>${e.to}`).join(";")].join("|");
        const signature = `${layoutKey}|${heightsDigest(heights)}|${refit}`;
        if (signature === asked) return;
        asked = signature;
        // The standing layout was made for another map or shape: it comes down now, and the
        // synchronous layout stands until this ask answers.
        if (storedLayoutKey !== layoutKey) setLaid(null);
        const tile = { width: NODE_W, height: tileH };
        const ask = (ids: string[], edges: readonly AtlasEdge[], scope: string) =>
            layoutGraphInWorker({ nodes: ids.map((id) => ({ id })), edges: engineEdges(edges), tile, wrapWidth, gapX: GAP_X, gapY: GAP_Y, direction: "DOWN" }, scope);
        void (async () => {
            if (seat) {
                const known = new Set(keys);
                const edges = graph.edges.filter((e) => known.has(e.from) && known.has(e.to));
                const result = await ask(keys, edges, opts.scope);
                if (result && signature === asked) {
                    storedLayoutKey = layoutKey;
                    setLaid(engineSeatLayout(result, edges, heights));
                }
                return;
            }
            const regions = graph.regions.filter((r) => r.shown.length + r.orphans.length > 0);
            const results = await Promise.all(
                regions.map(async (r) => {
                    const ids = [...r.shown, ...r.orphans].map((n) => n.key);
                    const result = await ask(ids, intraEdges(graph, new Set(ids)), `${opts.scope}:${r.key}`);
                    return [r.key, result] as const;
                })
            );
            if (signature !== asked || results.some(([, r]) => !r)) return;
            storedLayoutKey = layoutKey;
            setLaid(engineMachineLayout(graph, new Map(results as [string, LayoutGraphResult][]), shape, heights));
        })();
    });
    return laid;
}
