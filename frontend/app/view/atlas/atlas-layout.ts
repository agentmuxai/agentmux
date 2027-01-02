// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Atlas's layout (docs/specs/SPEC_ATLAS_AGENT_MAP_2026_11_13.md §6.5): where each node stands, in map pixels, so that
 * the whole map is in the pane with its cards as large as they can be.
 *
 * Every card stands on one grid of columns. A lead stands above its reports; the reports fill the columns under it, row
 * after row, each with its own reports under it as one block, so any lead can be as narrow as the pane needs, whoever its
 * reports lead. A block goes to the highest free place its columns have, the leftmost of them. The agents with no lead
 * and no reports come last. By machine, the agents of one host are one block, and the hosts are packed the same way.
 * A line to a report under the first row runs down the gap left of its column, and nothing ever stands in one.
 *
 * `fitMap` tries how many columns the map, a tree and a lead inside a tree may take, and keeps the picture that shows the
 * cards largest. It is made at once, from the agents and the pane as they are: there is no later answer to wait for.
 * It has no chance in it: the same agents and pane give the same picture.
 */

import type { AtlasEdge, AtlasGraph } from "./atlas-graph";
import type { AtlasLayoutMode } from "./atlas-layout-mode";

export const NODE_W = 140;
/** A name and a line under it, with a few pixels over and under them: the box is no taller than its words need. */
export const NODE_H = 36;
/** One line of a node's tasks (atlas.scss `.atlas-node__task`), and the room between the node's two lines and the first. */
export const TASK_LINE_H = 14;
export const TASKS_GAP = 3;
/** Under the last line, so its letters do not touch the node's bottom border. */
export const TASKS_PAD_BOTTOM = 3;

/**
 * The height of a card that says only its agent's state and name, in letters as large as fit (atlas.scss
 * `.atlas-node--compact`): what a map shows when its cards would otherwise be too small to read.
 */
export const COMPACT_H = 26;

/** The height of a node with `lines` lines of tasks under its name and state: `NODE_H` with none. */
export function nodeHeight(lines: number): number {
    return lines > 0 ? NODE_H + TASKS_GAP + lines * TASK_LINE_H + TASKS_PAD_BOTTOM : NODE_H;
}
/** How far the dashed frame of a container agent reaches past its node (atlas.scss `.atlas-node--container`). */
export const CONTAINER_FRAME_OUT = 7;
/** The gap between two nodes of a row, and between one level and the next. */
export const GAP_X = 20;
export const GAP_Y = 40;
/**
 * Between the rows a lead's reports are wrapped into. Under a report that has its own reports it is `REGION_GAP`, so the
 * next card is not taken for one of theirs.
 */
const REPORT_ROW_GAP = 16;
/** Between the edge of the map and its nodes: room for a container's frame (CONTAINER_FRAME_OUT) and a host's ring. */
const PAD = 10;
/** Between two groups of cards, one host's or one lead's with its reports, and the next: wide enough that a group reads as one. */
const REGION_GAP = 28;
/** Between a section's outline and its cards, and the height of its strip: over whole cards, and over compact ones with their larger letters. */
const FRAME_SIDE = 8;
export const STRIP_H = 24;
export const STRIP_H_COMPACT = 26;

/**
 * The gaps of the map. They are the ones above in the fitted view, and every one closes by the same share as the
 * person zooms in past it (`gapsAt`), so that a gap takes no more of the pane as the cards grow and more of them
 * are in view. In a pane with room to spare they open instead (`MAX_SPREAD`). The cards keep their size.
 */
export interface Gaps {
    /** The share of each full gap: 1 in the fitted view of a map that fills its pane. */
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
    /** Between a section's outline and its cards. */
    side: number;
}

const FULL_GAPS: Gaps = {
    spread: 1,
    x: GAP_X,
    level: GAP_Y,
    reportRow: REPORT_ROW_GAP,
    pad: PAD,
    region: REGION_GAP,
    frame: CONTAINER_FRAME_OUT,
    side: FRAME_SIDE,
};
/** The least share of a gap that is left, however far the person zooms in: a line and a frame still fit in it. */
export const MIN_SPREAD = 0.4;
/** How far the gaps open in a pane a small map does not fill. Further apart, a lead and its reports no longer read as one. */
export const MAX_SPREAD = 2;

/** The gaps at `spread`, that share of each full one. Opened gaps leave a section's outline as near its cards as the full ones do. */
export function gapsAt(spread = 1): Gaps {
    if (spread === 1 || !(spread > 0)) return FULL_GAPS;
    const s = Math.min(MAX_SPREAD, Math.max(MIN_SPREAD, spread));
    return {
        spread: s,
        x: GAP_X * s,
        level: GAP_Y * s,
        reportRow: REPORT_ROW_GAP * s,
        pad: PAD * s,
        region: REGION_GAP * s,
        frame: CONTAINER_FRAME_OUT * Math.min(1, s),
        side: FRAME_SIDE * Math.min(1, s),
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

/** The outlined section round a computer's cards, or round a lead's with its reports (`members`, the lead first). */
export interface FrameBox extends RegionBox {
    members?: string[];
}

export interface AtlasLayout {
    /** What is drawn round the cards: a section per computer (By machine), or per lead with no lead of its own (By seat). */
    frames: FrameBox[];
    /** The height of a section's strip. */
    strip: number;
    regions: RegionBox[];
    /** Every node's top left, by agent key. */
    nodes: Map<string, Placed>;
    width: number;
    height: number;
    /**
     * The reports not in the first row under their lead, by report key, with the lead's key: only the line from that
     * lead to that report is drawn down the gap beside the rows above it (atlas-edge-path.ts).
     */
    wrapped: ReadonlyMap<string, string>;
    /** Those of them whose line goes down at the right of the column: at its left runs the line of a lead lower down. */
    atRight: ReadonlySet<string>;
    /** The gaps it was made with: a wrapped report's line runs along the middle of two of them. */
    gaps: Gaps;
}

const NO_HEIGHTS: NodeHeights = new Map();

/** A pane's size, as the layout is formed for it. */
export interface PaneShape {
    w: number;
    h: number;
}

/**
 * The scale under which a whole card (two lines, the host and the area) no longer reads: its name, 11 px at life size, is
 * then under 8. A map that fits smaller than this shows compact cards, whose names are larger.
 */
export const MIN_READABLE_K = 0.72;
/** The largest scale a fit enlarges a small map to. */
export const FIT_MAX_K = 1.5;
/** The margin the fitted view leaves round the map. */
export const FIT_MARGIN = 10;
/** The scale from which a compact card's name reads well: under it the gaps close as well. */
const COMPACT_GOOD_K = 0.5;
/** A map that shows compact cards goes back to whole ones only from a scale this much over the floor, so it does not flicker. */
const WHOLE_AGAIN_K = MIN_READABLE_K * 1.06;
/** The picture on show is kept while its cards are no smaller than this share of the largest they could be now. */
const KEEP_SHARE = 0.93;
/** Two pictures within this share of each other's scale are as large (`bestOf` says which is taken). */
const SAME_SCALE = 0.005;
/** The most columns tried. */
const MAX_COLS = 40;
/**
 * What is tried in turn, by how many cards there are: `sub`, how many columns the reports of a lead inside a tree may take,
 * and `share`, the share of the map's columns one tree (By seat) or one host (By machine) may take. With more cards there is
 * more to place in each picture and less between one and the next, so fewer are tried. It goes by the count alone, never by
 * a clock: the same agents give the same picture on every computer.
 */
const TRIES = [
    { upTo: 60, sub: [1, 2, 3, 4, 6, 9], share: [1, 0.75, 0.5, 0.34] },
    { upTo: 120, sub: [1, 2, 4], share: [1, 0.5, 0.34] },
    { upTo: Number.POSITIVE_INFINITY, sub: [1, 2, 3], share: [1, 0.5] },
];

/** How a picture is formed: enough to make the same one again, with other gaps or heights. */
export interface MapForm {
    /** The most columns of the map. */
    cols: number;
    /** The most of one tree or one host. */
    treeCols: number;
    /** The most of a lead inside a tree. */
    subCols: number;
    /** Its cards say only a state and a name. */
    compact: boolean;
    /** The share of the gaps it is fitted with. */
    spread: number;
    /** The column each card with what is under it, and each host, stands in: it keeps it when the picture is made again. */
    at?: ReadonlyMap<string, number>;
}

export interface FittedMap {
    layout: AtlasLayout;
    form: MapForm;
    /** The scale the whole map is shown at. */
    k: number;
}

/** The trees of one group of agents: each agent with reports and no lead in the group, and the agents with neither. */
function treesOf(keys: readonly string[], edges: readonly AtlasEdge[]) {
    const inGroup = new Set(keys);
    const children = new Map<string, string[]>();
    const hasParent = new Set<string>();
    for (const e of edges) {
        if (!inGroup.has(e.from) || !inGroup.has(e.to) || e.from === e.to || hasParent.has(e.to)) continue;
        const of = children.get(e.from);
        if (of) of.push(e.to);
        else children.set(e.from, [e.to]);
        hasParent.add(e.to);
    }
    const roots = keys.filter((k) => !hasParent.has(k) && children.has(k));
    const loners = keys.filter((k) => !hasParent.has(k) && !children.has(k));
    // srv refuses a cycle, but a seat changing between two reads can show one for a moment: what no root reaches
    // stands with the loners, not lost.
    const reached = new Set<string>(loners);
    const walk = (k: string) => {
        if (reached.has(k)) return;
        reached.add(k);
        for (const c of children.get(k) ?? []) walk(c);
    };
    roots.forEach(walk);
    const stray = keys.filter((k) => !reached.has(k));
    for (const k of stray) children.delete(k);
    return { keys, roots, loners: [...loners, ...stray], children };
}

/**
 * Cards that move as one: a lead with everything under it, one card, or a host. It holds the blocks inside it and where
 * they stand; the cards themselves get their places only in the picture that is drawn (`cardsOf`).
 */
interface Block {
    key: string;
    /** In columns. */
    w: number;
    h: number;
    /** The card at its top, for a lead or a single agent: its column and its height. */
    head?: { col: number; h: number };
    /** What stands in it, under the head, from `top` down. */
    inside: readonly Block[];
    at: readonly { col: number; y: number }[];
    top: number;
    /** How many reports in it are not in the first row under their lead. */
    wrapped: number;
}

const NOTHING_INSIDE = { inside: [], at: [], top: 0, wrapped: 0 };

/** Every card of `block`, with its column and top from the block's corner. */
function cardsOf(block: Block, col: number, y: number, put: (key: string, col: number, y: number, h: number) => void, wrap: (report: string, lead: string) => void): void {
    if (block.head) put(block.key, col + block.head.col, y, block.head.h);
    block.inside.forEach((b, i) => {
        const place = block.at[i];
        if (block.head && place.y > 0) wrap(b.key, block.key);
        cardsOf(b, col + place.col, y + block.top + place.y, put, wrap);
    });
}

/** The gaps a picture is made with, the columns it keeps from the one before, and the ones it gives. */
interface Making {
    gaps: Gaps;
    keep?: ReadonlyMap<string, number>;
    given?: Map<string, number>;
    /** The room for a section's strip over its cards, and what has one: a computer, or a lead with its reports. */
    strip?: { h: number; over: "group" | "tree" };
    /** The trees and groups already made in this search, by their columns: most of them come again and again. */
    made?: Map<string, Block>;
}

/** Where `blocks` stand in at most `cols` columns: each in the column it had, or at the highest free place, the leftmost of them. */
function pack(blocks: readonly Block[], cols: number, m: Making, gapOf: (b: Block) => number) {
    const tops = new Array<number>(cols).fill(0);
    const at: { col: number; y: number }[] = [];
    let w = 0;
    let h = 0;
    for (const b of blocks) {
        const bw = Math.min(b.w, cols);
        let col = 0;
        let y = Number.POSITIVE_INFINITY;
        const kept = m.keep?.get(b.key);
        const [from, to] = kept !== undefined && kept + bw <= cols ? [kept, kept] : [0, cols - bw];
        for (let c = from; c <= to; c++) {
            let top = 0;
            for (let i = c; i < c + bw; i++) if (tops[i] > top) top = tops[i];
            if (top < y - 0.01) {
                y = top;
                col = c;
            }
        }
        for (let i = col; i < col + bw; i++) tops[i] = y + b.h + gapOf(b);
        at.push({ col, y });
        m.given?.set(b.key, col);
        w = Math.max(w, col + bw);
        h = Math.max(h, y + b.h);
    }
    return { at, w, h };
}

/** A group's agents as they are laid out: its trees, and the height of each card. */
interface Group {
    key: string;
    trees: ReturnType<typeof treesOf>;
    heightOf: (key: string) => number;
}

/** A lead with everything under it, in at most `cols` columns; a lead inside it takes at most `subCols`. */
function treeBlock(g: Group, root: string, cols: number, subCols: number, m: Making, inside = false): Block {
    const reports = g.trees.children.get(root) ?? [];
    const name = m.made && `${root}|${reports.length === 0 ? "" : `${cols}|${subCols}|${inside}`}`;
    const known = name && m.made!.get(name);
    if (known) return known;
    const block = newTreeBlock(g, root, reports, cols, subCols, m, inside);
    if (name) m.made!.set(name, block);
    return block;
}

function newTreeBlock(g: Group, root: string, reports: readonly string[], cols: number, subCols: number, m: Making, inside: boolean): Block {
    const headH = g.heightOf(root);
    if (reports.length === 0) return { key: root, w: 1, h: headH, head: { col: 0, h: headH }, ...NOTHING_INSIDE };
    // Those that lead others first, so the single cards fill the room beside them.
    const leads = reports.filter((r) => g.trees.children.has(r));
    const rest = reports.filter((r) => !g.trees.children.has(r));
    const blocks = [...leads, ...rest].map((r) => treeBlock(g, r, Math.min(cols, subCols), subCols, m, true));
    const placed = pack(blocks, cols, m, (b) => (b.inside.length > 0 ? m.gaps.region : m.gaps.reportRow));
    const top = headH + m.gaps.level;
    // Over the middle of its reports. Inside another tree it stands on the grid too: that tree's lines run down the gaps.
    const middle = (placed.w - 1) / 2;
    return {
        key: root,
        w: placed.w,
        h: top + placed.h,
        head: { col: inside ? Math.floor(middle) : middle, h: headH },
        inside: blocks,
        at: placed.at,
        top,
        wrapped: blocks.reduce((n, b, i) => n + b.wrapped + (placed.at[i].y > 0 ? 1 : 0), 0),
    };
}

/** A group's trees, then its agents with neither a lead nor reports, in at most `cols` columns. */
function groupBlock(g: Group, cols: number, treeCols: number, subCols: number, m: Making): Block {
    const name = `group|${g.key}|${cols}|${treeCols}|${subCols}`;
    const block = m.made?.get(name) ?? newGroupBlock(g, cols, treeCols, subCols, m);
    m.made?.set(name, block);
    return block;
}

function newGroupBlock(g: Group, cols: number, treeCols: number, subCols: number, m: Making): Block {
    const strip = m.strip;
    const trees = g.trees.roots.map((r) => {
        const tree = treeBlock(g, r, Math.min(cols, treeCols), subCols, m);
        return strip?.over === "tree" ? { key: `section:${r}`, w: tree.w, h: tree.h + strip.h, inside: [tree], at: [{ col: 0, y: 0 }], top: strip.h, wrapped: tree.wrapped } : tree;
    });
    // A loner has no reports here, so it is a tree of one card.
    const blocks = [...trees, ...g.trees.loners.map((k) => treeBlock(g, k, 1, 1, m))];
    const placed = pack(blocks, cols, m, (b) => (b.inside.length > 0 ? m.gaps.region : m.gaps.x));
    const top = strip?.over === "group" && blocks.length > 0 ? strip.h : 0;
    return { key: g.key, w: placed.w, h: placed.h + top, inside: blocks, at: placed.at, top, wrapped: blocks.reduce((n, b) => n + b.wrapped, 0) };
}

/** The groups a picture keeps together: every host's agents (By machine), or all of them (By seat). */
function groupsOf(graph: AtlasGraph, mode: AtlasLayoutMode, heights: NodeHeights, compact: boolean): Group[] {
    const heightOf = (k: string) => (compact ? COMPACT_H : (heights.get(k) ?? NODE_H));
    if (mode === "machine") {
        return graph.regions.map((r) => ({ key: r.key, trees: treesOf([...r.shown, ...r.orphans].map((n) => n.key), graph.edges), heightOf }));
    }
    const keys = [...graph.regions.flatMap((r) => r.shown), ...graph.regions.flatMap((r) => r.orphans)].map((n) => n.key);
    return [{ key: "", trees: treesOf(keys, graph.edges), heightOf }];
}

const stripHeight = (compact: boolean) => (compact ? STRIP_H_COMPACT : STRIP_H);

/** What a strip takes over its cards, with the room under it. */
const stripOf = (mode: AtlasLayoutMode, compact: boolean, gaps: Gaps): Making["strip"] => ({
    h: stripHeight(compact) + gaps.side,
    over: mode === "machine" ? "group" : "tree",
});

/** The sections of a layout: each computer's box, or each lead's with the cards under it, with the frame's own room round it. */
function framesOf(groups: readonly Group[], mode: AtlasLayoutMode, regions: readonly RegionBox[], nodes: ReadonlyMap<string, Placed>, compact: boolean, gaps: Gaps): FrameBox[] {
    const { side } = gaps;
    const round = (b: FrameBox): FrameBox => ({ ...b, x: b.x - side, w: b.w + side * 2, h: b.h + side });
    if (mode === "machine") return regions.filter((r) => r.w > 0).map(round);
    const head = stripHeight(compact) + side;
    return groups.flatMap((g) =>
        g.trees.roots.map((root) => {
            const members: string[] = [];
            const walk = (k: string) => {
                members.push(k);
                for (const c of g.trees.children.get(k) ?? []) walk(c);
            };
            walk(root);
            const at = members.map((k) => nodes.get(k)!);
            const x = Math.min(...at.map((p) => p.x));
            const y = Math.min(...at.map((p) => p.y)) - head;
            const right = Math.max(...at.map((p) => p.x + NODE_W));
            const bottom = Math.max(...at.map((p) => p.y + (p.h ?? NODE_H)));
            return round({ key: root, x, y, w: right - x, h: bottom - y, members });
        })
    );
}

/** The wrapped reports that have, in their own column and over them, a wrapped report of a lead under their own: on one side the two lines would read as one. */
function rightOfColumn(wrapped: ReadonlyMap<string, string>, nodes: ReadonlyMap<string, Placed>): Set<string> {
    const all = [...wrapped].map(([key, lead]) => ({ key, lead, at: nodes.get(key)!, leadY: nodes.get(lead)!.y }));
    const meets = (r: (typeof all)[number]) => all.some((o) => o.lead !== r.lead && o.at.x === r.at.x && o.at.y < r.at.y && o.leadY > r.leadY);
    return new Set(all.filter(meets).map((r) => r.key));
}

/** The picture's size and blocks, before any node is placed in pixels: what the search compares. */
function draft(groups: readonly Group[], mode: AtlasLayoutMode, form: Pick<MapForm, "cols" | "treeCols" | "subCols">, m: Making) {
    const { gaps } = m;
    const groupCols = mode === "machine" ? Math.min(form.cols, form.treeCols) : form.cols;
    const blocks = groups.map((g) => groupBlock(g, groupCols, form.treeCols, form.subCols, m));
    const placed = pack(blocks, form.cols, m, (b) => (b.w > 0 ? gaps.region : 0));
    // Two hosts side by side stand a little farther apart than two cards: each place a host starts at shifts the rest.
    const starts = [...new Set(placed.at.filter((_, i) => blocks[i].w > 0).map((p) => p.col))].sort((a, b) => a - b);
    const shift = (col: number) => starts.indexOf(col) * (gaps.region - gaps.x);
    const pitch = NODE_W + gaps.x;
    let w = 0;
    blocks.forEach((b, i) => {
        if (b.w > 0) w = Math.max(w, (placed.at[i].col + b.w) * pitch - gaps.x + shift(placed.at[i].col));
    });
    const empty = w === 0;
    return { blocks, placed, shift, pitch, width: empty ? 0 : w + gaps.pad * 2, height: empty ? 0 : placed.h + gaps.pad * 2 };
}

/** The scale at which a map of this size just fits `pane`, however large that is. */
function roomFor(map: { width: number; height: number }, pane: PaneShape): number {
    if (map.width <= 0 || map.height <= 0) return FIT_MAX_K;
    return Math.min((pane.w - FIT_MARGIN * 2) / map.width, (pane.h - FIT_MARGIN * 2) / map.height);
}

/** The scale the fitted view shows a map of this size at in `pane`: the whole of it, and no larger than `FIT_MAX_K`. */
export function fitScale(map: { width: number; height: number }, pane: PaneShape): number {
    return Math.min(roomFor(map, pane), FIT_MAX_K);
}

/**
 * The picture `form` describes, at `spread` of the gaps and with whole or compact cards. A zoom makes it again with closer
 * gaps: every card keeps its column.
 */
export function formMap(
    graph: AtlasGraph,
    mode: AtlasLayoutMode,
    form: MapForm,
    heights: NodeHeights = NO_HEIGHTS,
    spread = form.spread,
    compact = form.compact,
    given?: Map<string, number>
): AtlasLayout {
    const gaps = gapsAt(spread);
    const groups = groupsOf(graph, mode, heights, compact);
    const d = draft(groups, mode, form, { gaps, keep: form.at, given, strip: stripOf(mode, compact, gaps) });
    const nodes = new Map<string, Placed>();
    const wrapped = new Map<string, string>();
    const regions: RegionBox[] = [];
    d.blocks.forEach((b, i) => {
        const x = gaps.pad + d.placed.at[i].col * d.pitch;
        const y = gaps.pad + d.placed.at[i].y;
        if (b.w === 0) {
            if (mode === "machine") regions.push({ key: b.key, x: gaps.pad, y: gaps.pad, w: 0, h: 0 });
            return;
        }
        const dx = d.shift(d.placed.at[i].col);
        const put = (key: string, col: number, top: number, h: number) => {
            const place = { x: x + dx + col * d.pitch, y: y + top };
            nodes.set(key, h === NODE_H ? place : { ...place, h });
        };
        cardsOf(b, 0, 0, put, (report, lead) => wrapped.set(report, lead));
        if (mode === "machine") regions.push({ key: b.key, x: x + dx, y, w: b.w * d.pitch - gaps.x, h: b.h });
    });
    const frames = framesOf(groups, mode, regions, nodes, compact, gaps);
    return { frames, strip: stripHeight(compact), regions, nodes, width: d.width, height: d.height, wrapped, atRight: rightOfColumn(wrapped, nodes), gaps };
}

/** A picture the search has tried. */
interface Tried {
    form: MapForm;
    k: number;
    /** How many reports are not in the row right under their lead. */
    wrapped: number;
    room: number;
}

/**
 * The best of what was tried, `most` being the largest scale among it: of the pictures as large as that, the one with the
 * most reports right under their lead, then the one that suits the pane's shape. Each is measured against the largest, not
 * against the next, so a row of near ties can never walk down to smaller cards.
 */
function bestOf(tried: readonly Tried[], most: number): Tried {
    const large = tried.filter((a) => a.k >= most * (1 - SAME_SCALE));
    return large.reduce((best, a) =>
        a.wrapped < best.wrapped || (a.wrapped === best.wrapped && a.room > best.room * (1 + SAME_SCALE)) ? a : best
    );
}

/** The least height a map of these cards can have in `cols` columns: every column filled to the same height, no gap wider than it must be. */
function leastHeight(groups: readonly Group[], gaps: Gaps): (cols: number) => number {
    const gap = Math.min(gaps.x, gaps.reportRow);
    let all = 0;
    for (const g of groups) for (const k of g.trees.keys) all += g.heightOf(k) + gap;
    return (cols) => all / cols - gap + gaps.pad * 2;
}

/** What to try for these cards. Past the most reports a lead inside a tree has, more columns for them change nothing. */
function triesFor(groups: readonly Group[]) {
    let cards = 0;
    let most = 1;
    for (const { trees } of groups) {
        cards += trees.keys.length;
        for (const reports of trees.children.values()) for (const k of reports) most = Math.max(most, trees.children.get(k)?.length ?? 0);
    }
    const { sub, share } = TRIES.find((t) => cards <= t.upTo)!;
    return { subs: sub.filter((_, i) => i === 0 || sub[i - 1] < most), shares: share };
}

/** The largest picture with these cards and gaps, or null when none has a scale of `atLeast`. */
function largest(
    groups: readonly Group[],
    mode: AtlasLayoutMode,
    pane: PaneShape,
    look: Pick<MapForm, "compact" | "spread">,
    atLeast = 0
): Tried | null {
    const gaps = gapsAt(look.spread);
    const made = new Map<string, Block>();
    const least = leastHeight(groups, gaps);
    const all: Tried[] = [];
    let most = 0;
    /** No picture smaller than this can be the answer. */
    const floor = () => Math.max(most * (1 - SAME_SCALE), atLeast);
    const { subs, shares } = triesFor(groups);
    for (const subCols of subs) {
        for (const share of shares) {
            for (let cols = 1; cols <= MAX_COLS; cols++) {
                const treeCols = Math.max(1, Math.ceil(cols * share));
                if (share < 1 && treeCols === cols) continue;
                // So few columns are too tall for the pane, however well the cards pack.
                if ((pane.h - FIT_MARGIN * 2) / least(cols) < floor()) continue;
                const d = draft(groups, mode, { cols, treeCols, subCols }, { gaps, made, strip: stripOf(mode, look.compact, gaps) });
                const k = fitScale(d, pane);
                all.push({
                    form: { cols, treeCols, subCols, ...look },
                    k,
                    wrapped: d.blocks.reduce((n, b) => n + b.wrapped, 0),
                    room: roomFor(d, pane),
                });
                most = Math.max(most, k);
                // The width alone already makes the cards too small: more columns only do worse.
                if ((pane.w - FIT_MARGIN * 2) / d.width < floor()) break;
                // Nothing took the last column: another one changes nothing either.
                if (share === 1 && d.placed.w < cols) break;
            }
        }
    }
    return all.length > 0 && most >= atLeast ? bestOf(all, most) : null;
}

/** The last search for whole cards of a graph: the pane asks whether they fit with their task lines, then for the map. */
const lastWhole = new WeakMap<AtlasGraph, { of: string; heights: NodeHeights; atLeast: number; found: Tried | null }>();

/** The largest picture of whole cards, or null when none has a scale of `atLeast`. */
function largestWhole(graph: AtlasGraph, mode: AtlasLayoutMode, pane: PaneShape, heights: NodeHeights, atLeast: number): Tried | null {
    const of = `${mode}|${pane.w}x${pane.h}`;
    const last = lastWhole.get(graph);
    if (last && last.of === of && last.heights === heights && (last.found || atLeast >= last.atLeast)) {
        return last.found && last.found.k >= atLeast ? last.found : null;
    }
    const found = largest(groupsOf(graph, mode, heights, false), mode, pane, { compact: false, spread: 1 }, atLeast);
    lastWhole.set(graph, { of, heights, atLeast, found });
    return found;
}

/** Whether whole cards of these heights fit `pane` at a scale of `atLeast`. */
export function wholeCardsFit(graph: AtlasGraph, mode: AtlasLayoutMode, pane: PaneShape, heights: NodeHeights, atLeast: number): boolean {
    return pane.w > 0 && pane.h > 0 && largestWhole(graph, mode, pane, heights, atLeast) !== null;
}

/** The best picture for `pane`: whole cards while they can be read, then compact ones, then those with the gaps closed. */
function bestFor(graph: AtlasGraph, mode: AtlasLayoutMode, pane: PaneShape, heights: NodeHeights, leastWhole: number): Tried {
    const whole = largestWhole(graph, mode, pane, heights, leastWhole);
    if (whole) return whole;
    const cards = groupsOf(graph, mode, heights, true);
    return (
        largest(cards, mode, pane, { compact: true, spread: 1 }, COMPACT_GOOD_K) ??
        largest(cards, mode, pane, { compact: true, spread: MIN_SPREAD })!
    );
}

/**
 * The map laid out for `pane`: the picture that shows the whole of it with the largest cards. When whole cards would be too
 * small to read, the cards say only the state and the name, in larger letters; when those get small too, the gaps close.
 * `held` is the picture on show for the same pane: it is kept while its cards are about as large as the best picture's, so
 * one agent more or less does not lay the whole map out anew, and however many come and go it is never far from the best.
 */
export function fitMap(
    graph: AtlasGraph,
    mode: AtlasLayoutMode,
    pane: PaneShape,
    heights: NodeHeights = NO_HEIGHTS,
    held?: MapForm
): FittedMap {
    // A pane with no more than the margins in it has no room for any picture: it is laid out for the least that has.
    const side = (length: number) => Math.max(length, FIT_MARGIN * 2 + 1);
    const measured = pane.w > 0 && pane.h > 0;
    const area = measured ? { w: side(pane.w), h: side(pane.h) } : { w: 1000, h: 700 };
    const best = bestFor(graph, mode, area, heights, held?.compact ? WHOLE_AGAIN_K : MIN_READABLE_K);
    if (held && held.compact === best.form.compact) {
        // Its gaps may have been opened for fewer cards: how large it can be shown goes by the full ones.
        const full = { ...held, spread: Math.min(1, held.spread) };
        const now = drawn(graph, mode, full, heights);
        const k = fitScale(now.layout, area);
        if (k >= best.k * KEEP_SHARE && (held.compact || k >= MIN_READABLE_K)) return opened(graph, mode, { ...now, k }, area, heights);
    }
    const map = { ...drawn(graph, mode, best.form, heights), k: best.k };
    return measured ? opened(graph, mode, map, area, heights) : map;
}

/** A map already at the largest scale, in a pane it does not fill: the same picture with its gaps opened as far as there is room. */
function opened(graph: AtlasGraph, mode: AtlasLayoutMode, map: FittedMap, area: PaneShape, heights: NodeHeights): FittedMap {
    if (map.k < FIT_MAX_K || map.form.spread !== 1 || map.layout.width <= 0) return map;
    const at = (spread: number): FittedMap => {
        const form = { ...map.form, spread };
        return { form, layout: formMap(graph, mode, form, heights), k: FIT_MAX_K };
    };
    const fits = (m: FittedMap) => roomFor(m.layout, area) >= FIT_MAX_K;
    const widest = at(MAX_SPREAD);
    if (fits(widest)) return widest;
    // Every length of the map is the cards' own and a share of the gaps, so between the two it grows in a straight line, or under one.
    const share = (least: number, most: number, room: number) => (most - least < 0.01 ? 1 : (room - least) / (most - least));
    const part = Math.min(
        share(map.layout.width, widest.layout.width, (area.w - FIT_MARGIN * 2) / FIT_MAX_K),
        share(map.layout.height, widest.layout.height, (area.h - FIT_MARGIN * 2) / FIT_MAX_K)
    );
    const between = at(1 + Math.max(0, Math.min(1, part)) * (MAX_SPREAD - 1));
    return fits(between) ? between : map;
}

/** `form` drawn, with the columns it gave its cards. */
function drawn(graph: AtlasGraph, mode: AtlasLayoutMode, form: MapForm, heights: NodeHeights): Omit<FittedMap, "k"> {
    const at = new Map<string, number>();
    const layout = formMap(graph, mode, form, heights, form.spread, form.compact, at);
    return { form: { ...form, at }, layout };
}
