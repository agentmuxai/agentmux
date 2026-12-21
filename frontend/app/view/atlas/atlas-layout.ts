// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Atlas's layout (docs/specs/SPEC_ATLAS_AGENT_MAP_2026_11_13.md §5.7): where each group of a host's nodes and each
 * node stands, in map pixels. Nothing draws a group (the host is an attribute of the node, atlas-hosts.ts): it only keeps
 * the nodes of one host together. It is deterministic and has no physics, so the map does not move when a refresh
 * brings the same agents: groups are placed left to right and wrap to a new row; inside one, the agents that have reports form trees
 * (a lead above its reports, centred over them), and the agents with none and no lead stand in a wrapped grid below.
 * A machine's containers that no agent uses stand at the end of that grid. The review bot and CI stand in a region
 * of their own on a row of its own under the machines', so that a line from one of them to an agent crosses open
 * map and does not run along the row the agent stands in, behind its neighbours.
 */

import type { AtlasEdge, AtlasGraph } from "./atlas-graph";

export const NODE_W = 140;
/** A name and a line under it, with a few pixels over and under them: the box is no taller than its words need. */
export const NODE_H = 36;
/** One line of a node's tasks (atlas.scss `.atlas-node__task`), and the room between the node's two lines and the first. */
export const TASK_LINE_H = 14;
export const TASKS_GAP = 3;
/** Under the last line, so its letters do not touch the node's bottom border. */
export const TASKS_PAD_BOTTOM = 3;

/** The height of a node with `lines` lines of tasks under its name and state: `NODE_H` with none. */
export function nodeHeight(lines: number): number {
    return lines > 0 ? NODE_H + TASKS_GAP + lines * TASK_LINE_H + TASKS_PAD_BOTTOM : NODE_H;
}
/** How far the dashed frame of a container agent reaches past its node (atlas.scss `.atlas-node--container`). */
export const CONTAINER_FRAME_OUT = 7;
/** The gap between two nodes of a row, and between one level and the next. */
export const GAP_X = 14;
export const GAP_Y = 40;
/** Between the rows a lead's reports are wrapped into. */
const REPORT_ROW_GAP = 24;
/** Between the edge of the map and its nodes: room for a container's frame (CONTAINER_FRAME_OUT) and a host's ring. */
const PAD = 10;
/** Between the groups of two hosts, side by side or one row under another: wide enough that a group reads as one. */
const REGION_GAP = 28;
/** A row of regions wraps once it would be wider than this. */
export const ROW_MAX_W = 1400;
/** The columns of the grid the agents with no lead and no reports stand in. */
const GRID_COLS = 5;

/**
 * The gaps of the map. They are the ones above in the fitted view, and every one closes by the same share as the
 * person zooms in past it (`gapsAt`), so that a gap takes no more of the pane as the cards grow and more of them
 * are in view. The cards keep their size.
 */
export interface Gaps {
    /** The share of each full gap that is left: 1 in the fitted view. */
    spread: number;
    /** Between two nodes of a row, and between two rows of the grid of agents with no lead. */
    x: number;
    /** Between a lead's row and its reports'. */
    level: number;
    /** Between the rows a lead's reports are wrapped into. */
    reportRow: number;
    /** Between the edge of the map and its nodes. */
    pad: number;
    /** Between the groups of two hosts, side by side or one row under another. */
    region: number;
    /** How far the dashed frame of a container agent reaches past its node. */
    frame: number;
}

const FULL_GAPS: Gaps = {
    spread: 1,
    x: GAP_X,
    level: GAP_Y,
    reportRow: REPORT_ROW_GAP,
    pad: PAD,
    region: REGION_GAP,
    frame: CONTAINER_FRAME_OUT,
};
/** The least share of a gap that is left, however far the person zooms in: a line and a frame still fit in it. */
export const MIN_SPREAD = 0.4;

/** The gaps at `spread`: the full ones at 1 or more, and under 1 that share of each, no less than `MIN_SPREAD`. */
export function gapsAt(spread = 1): Gaps {
    if (!(spread < 1)) return FULL_GAPS;
    const s = Math.max(MIN_SPREAD, spread);
    return {
        spread: s,
        x: GAP_X * s,
        level: GAP_Y * s,
        reportRow: REPORT_ROW_GAP * s,
        pad: PAD * s,
        region: REGION_GAP * s,
        frame: CONTAINER_FRAME_OUT * s,
    };
}

export interface Placed {
    x: number;
    y: number;
    /** Its height when it is not `NODE_H`: a node that lists tasks is taller. */
    h?: number;
}

/** The heights of the nodes that are not `NODE_H` tall, by key (`nodeHeight`). */
export type NodeHeights = ReadonlyMap<string, number>;

/** The room the nodes of one host take: not drawn, only kept together. */
export interface RegionBox extends Placed {
    key: string;
    w: number;
    h: number;
}

export interface AtlasLayout {
    regions: RegionBox[];
    /** Every node's top left, by agent key. */
    nodes: Map<string, Placed>;
    width: number;
    height: number;
    /**
     * The reports the layout wrapped onto a later row than the one under their lead, by report key, with the lead's key:
     * only the line from that lead to that report is drawn down the gap beside the rows above it (atlas-edge-path.ts).
     */
    wrapped: ReadonlyMap<string, string>;
    /** The gaps it was made with: a wrapped report's line runs along the middle of two of them. */
    gaps: Gaps;
}

const NO_HEIGHTS: NodeHeights = new Map();

/** A node's place: its height is kept only when it is not the usual one. */
function placed(x: number, y: number, h: number): Placed {
    return h === NODE_H ? { x, y } : { x, y, h };
}

/** The trees of one region: each root that has reports, with the subtree it heads, in the order given. */
function treesOf(keys: readonly string[], edges: readonly AtlasEdge[]) {
    const inRegion = new Set(keys);
    const children = new Map<string, string[]>();
    const hasParent = new Set<string>();
    for (const e of edges) {
        if (!inRegion.has(e.from) || !inRegion.has(e.to) || e.from === e.to || hasParent.has(e.to)) continue;
        children.set(e.from, [...(children.get(e.from) ?? []), e.to]);
        hasParent.add(e.to);
    }
    const roots = keys.filter((k) => !hasParent.has(k) && children.has(k));
    const loners = keys.filter((k) => !hasParent.has(k) && !children.has(k));
    // srv refuses a cycle, but a seat changing between two reads can show one for a moment: what no root reaches
    // stands with the loners, not lost.
    const reached = new Set<string>();
    const walk = (k: string) => {
        if (reached.has(k)) return;
        reached.add(k);
        for (const c of children.get(k) ?? []) walk(c);
    };
    roots.forEach(walk);
    for (const k of loners) reached.add(k);
    const stray = keys.filter((k) => !reached.has(k));
    return { roots, loners: [...loners, ...stray], children };
}

export interface RegionLayout {
    nodes: Map<string, Placed>;
    w: number;
    h: number;
    /** The reports wrapped onto a later row than the one under their lead, by report key, with their lead's key. */
    wrapped: Map<string, string>;
}

/**
 * One region's nodes at positions relative to its top left, and the size its nodes need. `reportCols` is the most
 * reports a lead keeps in one row: a lead whose reports are all agents with none of their own, and more than that many,
 * stands them in rows of `reportCols` under it (centred), so a machine with a wide lead need not be as wide as its
 * reports side by side. Unlimited, a lead's reports are one row.
 */
function layoutRegion(
    keys: readonly string[],
    edges: readonly AtlasEdge[],
    gridCols = GRID_COLS,
    reportCols = Number.POSITIVE_INFINITY,
    gaps: Gaps = FULL_GAPS,
    heights: NodeHeights = NO_HEIGHTS
): RegionLayout {
    const { roots, loners, children } = treesOf(keys, edges);
    const nodes = new Map<string, Placed>();
    const wrapped = new Map<string, string>();
    const heightOf = (k: string) => heights.get(k) ?? NODE_H;
    /** Where the trees put a node, before the rows' tops are known: its row is a depth and, within it, a wrapped row. */
    const stood: { k: string; x: number; depth: number; row: number }[] = [];
    let slot = 0;
    const put = (k: string, x: number, depth: number, row = 0) => stood.push({ k, x, depth, row });
    const place = (k: string, depth: number, seen: Set<string>): number => {
        seen.add(k);
        const kids = (children.get(k) ?? []).filter((c) => !seen.has(c));
        let x: number;
        if (kids.length === 0) {
            x = slot++ * (NODE_W + gaps.x);
        } else if (kids.length > reportCols && kids.every((c) => (children.get(c) ?? []).length === 0)) {
            const first = slot;
            kids.forEach((c, i) => {
                seen.add(c);
                const row = Math.floor(i / reportCols);
                if (row > 0) wrapped.set(c, k);
                put(c, (first + (i % reportCols)) * (NODE_W + gaps.x), depth + 1, row);
            });
            slot += reportCols;
            x = ((first + (first + reportCols - 1)) / 2) * (NODE_W + gaps.x);
        } else {
            const xs = kids.map((c) => place(c, depth + 1, seen));
            x = (xs[0] + xs[xs.length - 1]) / 2;
        }
        put(k, x, depth);
        return x;
    };
    const seen = new Set<string>();
    for (const r of roots) place(r, 0, seen);

    // A row is as tall as its tallest node, and the next level starts a gap under the level's first row (a lead's wrapped
    // rows lie beside whatever stands at the levels below, as they always have).
    const rowHeight = new Map<string, number>();
    for (const n of stood) rowHeight.set(`${n.depth}:${n.row}`, Math.max(rowHeight.get(`${n.depth}:${n.row}`) ?? 0, heightOf(n.k)));
    const rowH = (depth: number, row: number) => rowHeight.get(`${depth}:${row}`) ?? NODE_H;
    const levelTop: number[] = [];
    let top = 0;
    const deepest = Math.max(-1, ...stood.map((n) => n.depth));
    for (let d = 0; d <= deepest; d++) {
        levelTop[d] = top;
        top += rowH(d, 0) + gaps.level;
    }
    const rowTop = (depth: number, row: number) => {
        let y = levelTop[depth];
        for (let r = 0; r < row; r++) y += rowH(depth, r) + gaps.reportRow;
        return y;
    };
    /** The lowest edge of a node the trees have placed. */
    let bottom = 0;
    for (const n of stood) {
        const y = rowTop(n.depth, n.row);
        nodes.set(n.k, placed(n.x, y, heightOf(n.k)));
        bottom = Math.max(bottom, y + heightOf(n.k));
    }
    const treeW = slot === 0 ? 0 : slot * (NODE_W + gaps.x) - gaps.x;
    const treeH = bottom;

    // The agents with no lead and no reports, in a grid under the trees.
    const cols = Math.min(gridCols, Math.max(loners.length, 1));
    const gridTop = treeH > 0 ? treeH + gaps.level : 0;
    let gridY = gridTop;
    for (let first = 0; first < loners.length; first += cols) {
        const row = loners.slice(first, first + cols);
        row.forEach((k, i) => nodes.set(k, placed(i * (NODE_W + gaps.x), gridY, heightOf(k))));
        gridY += Math.max(...row.map(heightOf)) + gaps.x;
    }
    const gridW = loners.length === 0 ? 0 : cols * (NODE_W + gaps.x) - gaps.x;
    const gridH = loners.length === 0 ? 0 : gridY - gaps.x - gridTop;
    // Trees alone end at their lowest node: the gap under them is only for a grid.
    return { nodes, w: Math.max(treeW, gridW), h: loners.length === 0 ? treeH : gridTop + gridH, wrapped };
}

/** A pane's size, as the layout is formed for it. */
export interface PaneShape {
    w: number;
    h: number;
}

/**
 * The smallest scale the fitted view shrinks the map to: a card is then 84 by 22 px, the smallest where a name and
 * a state still read. Under it the view fills the pane in the shorter direction and the person pans along the other.
 */
export const MIN_READABLE_K = 0.6;
/** The largest scale a fit enlarges a small map to. */
export const FIT_MAX_K = 1.5;
/** The margin the fitted view leaves round the map (atlas-viewport.ts, FIT_MARGIN). */
const FIT_PAD = 16;
/** The columns the grid of agents with no lead may have, tried in turn. */
const GRID_COLS_CHOICES = [2, 3, 4, 5, 6];
/** The same for the By seat picture, which has no machine boxes to keep narrow: a wide pane may take far more columns, so its cards can grow (#47793). */
const SEAT_GRID_COLS_CHOICES = [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16];
/** The most reports of a lead one row may hold, tried in turn after the unwrapped row. */
const REPORT_COLS_CHOICES = [6, 4, 3, 2];

/**
 * The widths a lead's reports may be wrapped at: unlimited first, then each of REPORT_COLS_CHOICES that some lead has
 * more reports than (a wrap that changes nothing is not a candidate).
 */
function reportColsChoices(graph: AtlasGraph): number[] {
    const reports = new Map<string, number>();
    for (const e of graph.edges) reports.set(e.from, (reports.get(e.from) ?? 0) + 1);
    const widest = Math.max(0, ...reports.values());
    return [Number.POSITIVE_INFINITY, ...REPORT_COLS_CHOICES.filter((c) => widest > c)];
}

/** A host's group before it is placed: its inner layout and the size it needs. */
export interface Slot {
    key: string;
    inner: RegionLayout;
    w: number;
    h: number;
}

function slotOf(
    key: string,
    keys: readonly string[],
    edges: readonly AtlasEdge[],
    cols: number,
    reportCols = Number.POSITIVE_INFINITY,
    gaps: Gaps = FULL_GAPS,
    heights: NodeHeights = NO_HEIGHTS
): Slot {
    const inner = layoutRegion(keys, edges, cols, reportCols, gaps, heights);
    return keys.length === 0 ? { key, inner, w: 0, h: 0 } : { key, inner, w: inner.w, h: inner.h };
}

/** The slots a packed layout started a new row of regions at, by their index: what the same picture at closer gaps keeps. */
const ROW_STARTS = new WeakMap<AtlasLayout, ReadonlySet<number>>();

/**
 * The slots in rows. `wrap` is a width (a row wraps once it would be wider) or the slots that start a new row: a
 * picture rebuilt at closer gaps is narrower, and keeps its rows by where they broke, not by a width.
 */
export function shelfPack(
    slots: readonly Slot[],
    wrap: number | ReadonlySet<number>,
    gaps: Gaps = FULL_GAPS
): AtlasLayout {
    const boxes: RegionBox[] = [];
    const nodes = new Map<string, Placed>();
    const wrapped = new Map<string, string>();
    const rowStarts = new Set<number>();
    let x = 0;
    let y = 0;
    let rowH = 0;
    let width = 0;
    const newRow = () => {
        x = 0;
        y += rowH + gaps.region;
        rowH = 0;
    };
    const m = gaps.pad;
    const place = (s: Slot, i: number) => {
        // A host with no node to draw (its agents are stopped) takes no room.
        if (s.w === 0) {
            boxes.push({ key: s.key, x: x + m, y: y + m, w: 0, h: 0 });
            return;
        }
        if (typeof wrap === "number" ? x > 0 && x + s.w > wrap : wrap.has(i)) {
            newRow();
            rowStarts.add(i);
        }
        for (const [node, p] of s.inner.nodes) nodes.set(node, { ...p, x: m + x + p.x, y: m + y + p.y });
        for (const [report, lead] of s.inner.wrapped) wrapped.set(report, lead);
        boxes.push({ key: s.key, x: m + x, y: m + y, w: s.w, h: s.h });
        x += s.w + gaps.region;
        rowH = Math.max(rowH, s.h);
        width = Math.max(width, x - gaps.region);
    };
    slots.forEach(place);
    const empty = nodes.size === 0;
    const layout = { regions: boxes, nodes, width: empty ? 0 : width + m * 2, height: empty ? 0 : y + rowH + m * 2, wrapped, gaps };
    ROW_STARTS.set(layout, rowStarts);
    return layout;
}

/** The scale the fitted view would show `layout` at in `pane`, before the readable floor. */
export function fitScale(layout: { width: number; height: number }, pane: PaneShape): number {
    if (layout.width <= 0 || layout.height <= 0) return FIT_MAX_K;
    return Math.min((pane.w - FIT_PAD * 2) / layout.width, (pane.h - FIT_PAD * 2) / layout.height);
}

/** Two pictures whose cards fill their box within this share of each other count as equally full. */
const DENSE_EPS = 0.01;

/** A crossing-free picture fitting at this share of a crossing picture's scale still wins over it. */
const CROSSING_FREE_SHARE = 0.85;

const rowsOf = (l: AtlasLayout): number => new Set(l.regions.map((r) => r.y)).size;

/**
 * What a competing layout is scored on beyond its fit, when the caller can measure them: its lines'
 * inversions (a report drawn above its lead — a wrapped drawing can flow a tree segment that way) and
 * its lines through cards (counted by the caller, who owns the routing geometry).
 */
export interface PickScore {
    edges?: readonly AtlasEdge[];
    crossingsOf?: (layout: AtlasLayout) => number;
    /** Only the By seat picture (no region boxes) asks for density; the machine boxes have room of their own. */
    preferFull?: boolean;
}

/** The reports a layout drew above their lead. */
function inversionsOf(layout: AtlasLayout, edges: readonly AtlasEdge[]): number {
    let n = 0;
    for (const e of edges) {
        const from = layout.nodes.get(e.from);
        const to = layout.nodes.get(e.to);
        if (from && to && to.y < from.y - 1) n++;
    }
    return n;
}

/**
 * The candidate that fits `pane` best, in tiers: a picture whose lines cross no card, fitting at a
 * readable scale within a close share of the largest scale, over a merely larger crossing one; then
 * the largest scale (no larger than a fit enlarges to, and no smaller than a card reads at, where the
 * overflow is then what counts); then no inverted line over an inverted one and fewer lines through
 * cards over more; then the least empty room inside the picture (cards over its bounding box: a
 * taller, narrower grid under wide trees has the same scale and covers more of the pane, but half of
 * its box is empty), then the most of the pane covered, then the fewest rows.
 */
export function pickBest(candidates: readonly AtlasLayout[], pane: PaneShape, scoring: PickScore = {}): AtlasLayout {
    const edges = scoring.edges ?? [];
    const score = (l: AtlasLayout) => {
        const k = Math.max(MIN_READABLE_K, Math.min(FIT_MAX_K, fitScale(l, pane)));
        const raw = fitScale(l, pane);
        const dense =
            scoring.preferFull && l.width * l.height > 0
                ? [...l.nodes.values()].reduce((area, p) => area + NODE_W * (p.h ?? NODE_H), 0) / (l.width * l.height)
                : 0;
        return {
            k,
            raw,
            inversions: edges.length ? inversionsOf(l, edges) : 0,
            crossings: scoring.crossingsOf ? scoring.crossingsOf(l) : 0,
            dense,
            cover: Math.min(l.width * k, pane.w) * Math.min(l.height * k, pane.h),
            rows: rowsOf(l),
        };
    };
    let best = candidates[0];
    let bs = score(best);
    for (const c of candidates.slice(1)) {
        const s = score(c);
        // A crossing-free picture fitting readably at a close share of the scale is not passed over
        // for a barely larger crossing one; a far larger fit still wins on scale below.
        const cleanClose = (a: ReturnType<typeof score>, b: ReturnType<typeof score>) =>
            a.crossings === 0 && b.crossings > 0 && a.raw >= MIN_READABLE_K && a.k >= b.k * CROSSING_FREE_SHARE;
        // Under the floor every candidate shows at the floor, and the one that overflows least is the best.
        let better = cleanClose(s, bs);
        if (!better && !cleanClose(bs, s)) {
            const sameScale = Math.abs(s.k - bs.k) <= 1e-6;
            if (s.k > bs.k + 1e-6) {
                better = true;
            } else if (sameScale && s.k <= MIN_READABLE_K + 1e-6 && s.raw > bs.raw + 1e-6) {
                better = true;
            } else if (sameScale && Math.abs(s.raw - bs.raw) <= 1e-6) {
                if (s.inversions !== bs.inversions) better = s.inversions < bs.inversions;
                else if (s.crossings !== bs.crossings) better = s.crossings < bs.crossings;
                else if (s.dense > bs.dense + DENSE_EPS) better = true;
                else if (Math.abs(s.dense - bs.dense) <= DENSE_EPS) {
                    if (s.cover > bs.cover + 1) better = true;
                    else if (Math.abs(s.cover - bs.cover) <= 1) better = s.rows < bs.rows;
                }
            }
        }
        if (better) {
            best = c;
            bs = s;
        }
    }
    return best;
}

/** The widths a row of the slots may wrap at: the one that holds the first box, the first two, and so on. */
export function wrapWidths(slots: readonly Slot[]): number[] {
    const out = new Set<number>();
    let sum = 0;
    for (const s of slots) {
        sum += s.w;
        out.add(sum);
        sum += REGION_GAP;
    }
    return [...out];
}

/**
 * Where each region and node stands. With the pane's size the layout is formed for it: the machine boxes keep their
 * order and their insides, and the width a row wraps at and the columns of the grid of agents with no lead are the
 * ones that fit the pane best (docs/specs/SPEC_ATLAS_AGENT_MAP_2026_11_13.md §6.5). Without it, the fixed ones.
 * `spread` under 1 closes the gaps (`gapsAt`): the picture is the one chosen at the full gaps, so a zoom moves no
 * card to another row or column and no machine to another row. `heights` are the nodes taller than `NODE_H` (they list
 * tasks): a row is as tall as its tallest node.
 */
export function layoutAtlas(
    graph: AtlasGraph,
    pane?: PaneShape,
    spread = 1,
    heights: NodeHeights = NO_HEIGHTS,
    crossingsOf?: (layout: AtlasLayout) => number
): AtlasLayout {
    const gaps = gapsAt(spread);
    const build = (cols: number, reportCols: number, g: Gaps) => {
        const slots = graph.regions.map((r) =>
            slotOf(
                r.key,
                [...r.shown, ...r.orphans].map((n) => n.key),
                graph.edges,
                cols,
                reportCols,
                g,
                heights
            )
        );
        return { slots };
    };
    const packed = (cols: number, reportCols: number, wrap: number | ReadonlySet<number>, g: Gaps): AtlasLayout => {
        const { slots } = build(cols, reportCols, g);
        return shelfPack(slots, wrap, g);
    };
    if (!pane || pane.w <= 0 || pane.h <= 0) return packed(GRID_COLS, Number.POSITIVE_INFINITY, ROW_MAX_W, gaps);
    const candidates: AtlasLayout[] = [];
    const closed: (() => AtlasLayout)[] = [];
    // Unwrapped first: with nothing to gain from wrapping a lead's reports, the pick keeps the look it had.
    for (const reportCols of reportColsChoices(graph)) {
        for (const cols of GRID_COLS_CHOICES) {
            const { slots } = build(cols, reportCols, FULL_GAPS);
            // With no machine box (an empty or not-yet-loaded fleet) there is no width to choose.
            const wraps = slots.length > 0 ? wrapWidths(slots) : [ROW_MAX_W];
            for (const wrapW of wraps) {
                const full = shelfPack(slots, wrapW);
                candidates.push(full);
                closed.push(() => packed(cols, reportCols, ROW_STARTS.get(full) ?? wrapW, gaps));
            }
        }
    }
    const best = pickBest(candidates, pane, { edges: graph.edges, crossingsOf });
    return gaps === FULL_GAPS ? best : closed[candidates.indexOf(best)]();
}

/**
 * The By seat layout: every shown agent in one picture, whatever machine it is on, a lead above its reports. No
 * regions: the host is the node's label and ring. Stopped agents are not drawn (the bar counts them). The containers no
 * agent uses stand with the agents that have no lead. With the pane's size, the columns of the grid of
 * agents with no lead are the ones that fit it best. `spread` under 1 closes the gaps, as in `layoutAtlas`: the
 * columns are the ones chosen at the full gaps.
 */
export function layoutBySeat(
    graph: AtlasGraph,
    pane?: PaneShape,
    spread = 1,
    heights: NodeHeights = NO_HEIGHTS,
    crossingsOf?: (layout: AtlasLayout) => number
): AtlasLayout {
    const gaps = gapsAt(spread);
    if (!pane || pane.w <= 0 || pane.h <= 0) return seatWithCols(graph, GRID_COLS, Number.POSITIVE_INFINITY, gaps, heights);
    const choices = reportColsChoices(graph).flatMap((reportCols) =>
        SEAT_GRID_COLS_CHOICES.map((cols) => ({ cols, reportCols }))
    );
    const candidates = choices.map((c) => seatWithCols(graph, c.cols, c.reportCols, FULL_GAPS, heights));
    const best = pickBest(candidates, pane, { edges: graph.edges, crossingsOf, preferFull: true });
    if (gaps === FULL_GAPS) return best;
    const chosen = choices[candidates.indexOf(best)];
    return seatWithCols(graph, chosen.cols, chosen.reportCols, gaps, heights);
}

/**
 * The By seat picture with its trees stacked downward, one block under another, instead of side by
 * side: a tall pane gets a tall picture from several trees, where the side-by-side one spills past
 * its right edge at the readable floor with most of the pane empty below. The agents with no lead
 * keep their grid, under the trees. A candidate beside `layoutBySeat`, never instead of it: the
 * picker keeps whichever fits the pane's shape better. One tree alone stacks to itself.
 */
export function layoutBySeatStacked(
    graph: AtlasGraph,
    pane?: PaneShape,
    spread = 1,
    heights: NodeHeights = NO_HEIGHTS,
    crossingsOf?: (layout: AtlasLayout) => number
): AtlasLayout {
    const gaps = gapsAt(spread);
    if (!pane || pane.w <= 0 || pane.h <= 0) return stackedWithCols(graph, GRID_COLS, Number.POSITIVE_INFINITY, gaps, heights);
    const colsChoices = [2, 3, 4, 5, 6, 8];
    // A tree block wraps its reports like the side-by-side picture's own choices do: unwrapped, one
    // wide tree (a lead with many reports) is itself wider than a tall pane, and stacking saves nothing.
    const choices = reportColsChoices(graph).flatMap((reportCols) => colsChoices.map((cols) => ({ cols, reportCols })));
    const candidates = choices.map((c) => stackedWithCols(graph, c.cols, c.reportCols, FULL_GAPS, heights));
    const best = pickBest(candidates, pane, { edges: graph.edges, crossingsOf, preferFull: true });
    if (gaps === FULL_GAPS) return best;
    const chosen = choices[candidates.indexOf(best)];
    return stackedWithCols(graph, chosen.cols, chosen.reportCols, gaps, heights);
}

/**
 * One tree as a block: each report heads its own block, and the blocks stand in rows of
 * `reportCols` in aligned columns, so a lead's widest layer wraps into rows even when some of its
 * reports have reports of their own (the synchronous region layout wraps only leaf reports). The
 * columns are as wide as their widest block and each report stands at its block's left edge, so a
 * wrapped report's line, which runs down the gap left of its card, passes no card above it. The
 * block's root stands over its columns' middle; a nested block's root is its left edge.
 */
function treeBlock(
    root: string,
    children: ReadonlyMap<string, readonly string[]>,
    reportCols: number,
    gaps: Gaps,
    heights: NodeHeights,
    seen: Set<string>,
    rootAtLeft: boolean
): RegionLayout {
    seen.add(root);
    const heightOf = (k: string) => heights.get(k) ?? NODE_H;
    const kids = (children.get(root) ?? []).filter((c) => !seen.has(c));
    if (kids.length === 0) return { nodes: new Map([[root, placed(0, 0, heightOf(root))]]), w: NODE_W, h: heightOf(root), wrapped: new Map() };
    const blocks = kids.map((c) => treeBlock(c, children, reportCols, gaps, heights, seen, true));
    const perRow = kids.length > reportCols ? reportCols : kids.length;
    const colW = Array.from({ length: perRow }, (_, j) => Math.max(...blocks.filter((_, i) => i % perRow === j).map((b) => b.w)));
    const colX: number[] = [];
    colW.forEach((wCol, j) => colX.push(j === 0 ? 0 : colX[j - 1] + colW[j - 1] + gaps.x));
    const w = Math.max(NODE_W, colX[perRow - 1] + colW[perRow - 1]);
    const nodes = new Map<string, Placed>();
    const wrapped = new Map<string, string>();
    nodes.set(root, placed(rootAtLeft ? 0 : (w - NODE_W) / 2, 0, heightOf(root)));
    let y = heightOf(root) + gaps.level;
    for (let start = 0; start < blocks.length; start += perRow) {
        const rowBlocks = blocks.slice(start, start + perRow);
        const rowIdx = start / perRow;
        rowBlocks.forEach((block, j) => {
            if (rowIdx > 0) wrapped.set(kids[start + j], root);
            for (const [key, p] of block.nodes) nodes.set(key, placed(p.x + colX[j], p.y + y, heightOf(key)));
            for (const [report, lead] of block.wrapped) wrapped.set(report, lead);
        });
        y += Math.max(...rowBlocks.map((b) => b.h)) + gaps.level;
    }
    return { nodes, w, h: y - gaps.level, wrapped };
}

function stackedWithCols(
    graph: AtlasGraph,
    lonerCols: number,
    reportCols: number,
    gaps: Gaps,
    heights: NodeHeights
): AtlasLayout {
    const keys = [
        ...graph.regions.flatMap((r) => r.shown.map((a) => a.key)),
        ...graph.regions.flatMap((r) => r.orphans.map((o) => o.key)),
    ];
    const { roots, loners, children } = treesOf(keys, graph.edges);
    const nodes = new Map<string, Placed>();
    const wrapped = new Map<string, string>();
    const heightOf = (k: string) => heights.get(k) ?? NODE_H;
    let y = 0;
    let w = 0;
    for (const root of roots) {
        const inner = treeBlock(root, children, reportCols, gaps, heights, new Set(), false);
        for (const [key, p] of inner.nodes) nodes.set(key, { ...p, x: gaps.pad + p.x, y: gaps.pad + y + p.y });
        for (const [report, lead] of inner.wrapped) wrapped.set(report, lead);
        w = Math.max(w, inner.w);
        y += inner.h;
        if (inner.h > 0) y += gaps.level;
    }
    // The level after the last tree is the grid's gap; with no grid it comes back off.
    if (loners.length === 0) y = Math.max(0, y - gaps.level);
    const cols = Math.min(lonerCols, Math.max(loners.length, 1));
    let gridY = y;
    for (let first = 0; first < loners.length; first += cols) {
        const row = loners.slice(first, first + cols);
        row.forEach((k, i) => nodes.set(k, placed(gaps.pad + i * (NODE_W + gaps.x), gaps.pad + gridY, heightOf(k))));
        w = Math.max(w, row.length * (NODE_W + gaps.x) - gaps.x);
        gridY += Math.max(...row.map(heightOf)) + gaps.x;
    }
    if (nodes.size === 0) return { regions: [], nodes, width: 0, height: 0, wrapped: new Map(), gaps };
    return { regions: [], nodes, width: w + gaps.pad * 2, height: (loners.length > 0 ? gridY - gaps.x : y) + gaps.pad * 2, wrapped, gaps };
}

function seatWithCols(
    graph: AtlasGraph,
    cols: number,
    reportCols = Number.POSITIVE_INFINITY,
    gaps: Gaps = FULL_GAPS,
    heights: NodeHeights = NO_HEIGHTS
): AtlasLayout {
    const keys = [
        ...graph.regions.flatMap((r) => r.shown.map((a) => a.key)),
        ...graph.regions.flatMap((r) => r.orphans.map((o) => o.key)),
    ];
    const inner = layoutRegion(keys, graph.edges, cols, reportCols, gaps, heights);
    const nodes = new Map<string, Placed>();
    for (const [key, p] of inner.nodes) nodes.set(key, { ...p, x: gaps.pad + p.x, y: gaps.pad + p.y });
    if (nodes.size === 0) return { regions: [], nodes, width: 0, height: 0, wrapped: new Map(), gaps };
    return {
        regions: [],
        nodes,
        width: inner.w + gaps.pad * 2,
        height: inner.h + gaps.pad * 2,
        wrapped: inner.wrapped,
        gaps,
    };
}
