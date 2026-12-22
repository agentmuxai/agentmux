// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Atlas map laid out to best fit the pane's shape — wide or tall — by candidates of two kinds
 * competing in atlas-layout.ts's `pickBest`: the synchronous layouts of atlas-layout.ts itself, and
 * the shared wrapping engine (drone-layout.ts `layoutGraph`, the engine the Drone canvas and the
 * Factory use) asked at several wrap widths. Leads stand above their reports in both (the engine's
 * DOWN direction for its candidates); a host's agents stay together in machine mode (one engine ask
 * per region, the regions then shelf-packed by atlas-layout.ts's own packer). Further-lead lines
 * place nothing, exactly as before: only a primary lead's line is an engine edge.
 *
 * Fit is scored first, then a layout with a report above its lead loses to one without, then fewer
 * lines through cards wins (`pickAtlasCandidate`). The asks are superseded per scope by the runner,
 * the pane shape settles before an ask is made (atlas-pan-zoom.ts), and the gap spread is bucketed:
 * a standing layout is kept until the new competition answers, so neither a resize nor a zoom ever
 * jumps the cards between two layouts mid-gesture.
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
    layoutAtlas,
    layoutBySeat,
    layoutBySeatStacked,
    MIN_SPREAD,
    pickBest,
    shelfPack,
    wrapWidths,
    GAP_X,
    GAP_Y,
    NODE_H,
    NODE_W,
    type AtlasLayout,
    type Gaps,
    type NodeHeights,
    type PaneShape,
    type Placed,
    type RegionLayout,
    type Slot,
} from "./atlas-layout";
import { edgePoints } from "./atlas-edge-path";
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
export function engineSeatLayout(
    result: LayoutGraphResult,
    edges: readonly AtlasEdge[],
    heights: NodeHeights,
    gaps: Gaps = gapsAt(1)
): AtlasLayout {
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
    heights: NodeHeights,
    gaps: Gaps = gapsAt(1)
): AtlasLayout {
    const slots: Slot[] = graph.regions.map((r) => {
        const keys = [...r.shown, ...r.orphans].map((n) => n.key);
        const result = byRegion.get(r.key);
        const inner: RegionLayout = result
            ? engineRegionLayout(result, intraEdges(graph, new Set(keys)), heights)
            : { nodes: new Map(), w: 0, h: 0, wrapped: new Map() };
        return keys.length === 0 ? { key: r.key, inner, w: 0, h: 0 } : { key: r.key, inner, w: inner.w, h: inner.h };
    });
    if (slots.length === 0) return shelfPack(slots, 0, gaps);
    const candidates = wrapWidths(slots).map((wrapW) => shelfPack(slots, wrapW, gaps));
    return pickBest(candidates, shape, { edges: graph.edges });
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

/** How many of the map's lines pass over a third card's face: one per (line, card) pair it crosses. */
export function countLineCrossings(graph: AtlasGraph, layout: AtlasLayout): number {
    const cards = [...layout.nodes.entries()];
    let crossings = 0;
    for (const e of [...graph.edges, ...graph.alsoEdges]) {
        const from = layout.nodes.get(e.from);
        const to = layout.nodes.get(e.to);
        if (!from || !to) continue;
        const pts = edgePoints(from, to, layout.wrapped.get(e.to) === e.from, layout.gaps);
        let minX = Number.POSITIVE_INFINITY;
        let maxX = Number.NEGATIVE_INFINITY;
        let minY = Number.POSITIVE_INFINITY;
        let maxY = Number.NEGATIVE_INFINITY;
        for (const p of pts) {
            minX = Math.min(minX, p.x);
            maxX = Math.max(maxX, p.x);
            minY = Math.min(minY, p.y);
            maxY = Math.max(maxY, p.y);
        }
        for (const [key, card] of cards) {
            if (key === e.from || key === e.to) continue;
            const h = card.h ?? NODE_H;
            if (card.x + NODE_W < minX || card.x > maxX || card.y + h < minY || card.y > maxY) continue;
            let hit = false;
            for (let i = 0; i < pts.length - 1 && !hit; i++) {
                const a = pts[i];
                const b = pts[i + 1];
                const steps = Math.min(40, Math.max(2, Math.ceil(Math.hypot(b.x - a.x, b.y - a.y) / 4)));
                for (let s = 0; s <= steps && !hit; s++) {
                    const x = a.x + ((b.x - a.x) * s) / steps;
                    const y = a.y + ((b.y - a.y) * s) / steps;
                    hit = x > card.x + 1 && x < card.x + NODE_W - 1 && y > card.y + 1 && y < card.y + h - 1;
                }
            }
            if (hit) crossings++;
        }
    }
    return crossings;
}

/** The candidates for one picture, best first by fit, then inversions, then lines through cards. */
export function pickAtlasCandidate(candidates: readonly AtlasLayout[], pane: PaneShape, graph: AtlasGraph, preferFull = false): AtlasLayout {
    return pickBest(candidates, pane, {
        edges: [...graph.edges, ...graph.alsoEdges],
        crossingsOf: (l) => countLineCrossings(graph, l),
        preferFull,
    });
}

/** The gap spread laid out at: round steps, so a zoom asks at most a handful of layouts, not one per wheel tick. */
function spreadBucket(spread: number): number {
    return spread >= 1 ? 1 : Math.max(MIN_SPREAD, Math.round(spread * 10) / 10);
}

/**
 * The best-fitting layout for the pane's shape now, from candidates of both kinds competing (see
 * `pickAtlasCandidate`): the synchronous layout (atlas-layout.ts) and the engine's at several wrap
 * widths — the engine's aspect target is soft for trees, so one ask overshoots or undershoots the pane
 * the next ask nails. Null until the first competition lands; the caller draws the synchronous layout
 * then (and while zoomed, at the spread now). Once a layout stands it is never taken down for a new
 * ask: a resize or zoom keeps it until the new competition answers, so no card ever jumps between two
 * layouts mid-gesture. `refit` is bumped by the Refit button to lay the map out again now, columns
 * held by nothing.
 */
export function useAtlasEngineLayout(opts: {
    graph: Accessor<AtlasGraph>;
    mode: Accessor<AtlasLayoutMode>;
    shape: Accessor<PaneShape>;
    /** The share of the gaps the view is at now (atlas-pan-zoom.ts `spread`): bucketed before asking. */
    spread: Accessor<number>;
    heights: Accessor<NodeHeights>;
    /** Names this pane's asks (`atlas:<block id>`), so panes never answer each other's asks. */
    scope: string;
    refit: Accessor<number>;
}): Accessor<AtlasLayout | null> {
    const [laid, setLaid] = createSignal<AtlasLayout | null>(null);
    let asked = "";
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
        const seat = mode === "seat";
        const keys = seat ? seatKeys(graph) : graph.regions.flatMap((r) => [...r.shown.map((a) => a.key), ...r.orphans.map((o) => o.key)]);
        if (keys.length === 0) return;
        const bucket = spreadBucket(opts.spread());
        heldCols = columnsWithHysteresis(shape.w, heldCols, NODE_W, GAP_X);
        const signature = [
            mode,
            shape.w,
            shape.h,
            bucket,
            engineTileHeight(heights),
            heightsDigest(heights),
            heldCols,
            refit,
            keys.join(","),
            graph.edges.map((e) => `${e.from}>${e.to}`).join(";"),
        ].join("|");
        if (signature === asked) return;
        asked = signature;
        const gaps = gapsAt(bucket);
        const tile = { width: NODE_W, height: engineTileHeight(heights) };
        const crossingsOf = (l: AtlasLayout) => countLineCrossings(graph, l);
        const sync = seat ? layoutBySeat(graph, shape, bucket, heights, crossingsOf) : layoutAtlas(graph, shape, bucket, heights, crossingsOf);
        // By seat in a tall pane can also stack its trees downward (atlas-layout.ts): one more
        // candidate, kept only where it fits better than the side-by-side picture.
        const stacked = seat ? layoutBySeatStacked(graph, shape, bucket, heights, crossingsOf) : null;
        const ask = (ids: string[], edges: readonly AtlasEdge[], wrapWidth: number, scope: string) =>
            layoutGraphInWorker(
                { nodes: ids.map((id) => ({ id })), edges: engineEdges(edges), tile, wrapWidth, gapX: gaps.x, gapY: gaps.level, direction: "DOWN" },
                scope
            );
        /** The column counts asked at: the pane's own, and narrower ones (the engine overshoots at the pane's width). */
        const colsChoices = [...new Set([heldCols, Math.ceil(heldCols * 0.6), Math.ceil(heldCols * 0.35), 2, 1].map((c) => Math.max(1, c)))];
        void (async () => {
            const engineCandidates: AtlasLayout[] = [];
            if (seat) {
                const known = new Set(keys);
                const edges = graph.edges.filter((e) => known.has(e.from) && known.has(e.to));
                const results = await Promise.all(
                    colsChoices.map((cols) => ask(keys, edges, wrapWidthWithinColumns(shape.w, cols, NODE_W, gaps.x), `${opts.scope}:s${cols}`))
                );
                for (const r of results) if (r) engineCandidates.push(engineSeatLayout(r, edges, heights, gaps));
            } else {
                const regions = graph.regions.filter((r) => r.shown.length + r.orphans.length > 0);
                for (const cols of colsChoices.slice(0, 3)) {
                    const wrapWidth = wrapWidthWithinColumns(shape.w, cols, NODE_W, gaps.x);
                    const results = await Promise.all(
                        regions.map(async (r) => {
                            const ids = [...r.shown, ...r.orphans].map((n) => n.key);
                            const result = await ask(ids, intraEdges(graph, new Set(ids)), wrapWidth, `${opts.scope}:${r.key}`);
                            return [r.key, result] as const;
                        })
                    );
                    if (!results.some(([, r]) => !r)) {
                        engineCandidates.push(engineMachineLayout(graph, new Map(results as [string, LayoutGraphResult][]), shape, heights, gaps));
                    }
                }
            }
            if (signature !== asked) return;
            setLaid(pickAtlasCandidate(stacked ? [sync, stacked, ...engineCandidates] : [sync, ...engineCandidates], shape, graph, seat));
        })();
    });
    return laid;
}
