// Copyright 2026, AgentMux Corp.
//
// The graph layout engine's core: fixed-size tiles in, positions out.
//
// `layoutGraph` wraps a long chain into rows that fit a target width (reading left to
// right like words), the way ELK's layered algorithm wraps with
// `elk.layered.wrapping.strategy`. The engine sits behind this one function — the
// caller hands over node ids, edges, the fixed tile size and the wrap width, and gets
// positions, wrapping bands and edge bend points back — so the implementation can be
// swapped without touching the canvas. Loop (back) edges are removed before the
// engine sees the graph and returned flagged: a back edge scrambles ELK's wrapped
// reading order (its cycle breaking makes arbitrary choices), and loops are drawn by
// the canvas itself. Everything here is pure and engine-injected, so it is unit
// tested on fixtures without a worker.

/** One node to place. `id` is the graph node's own id; order in the array is model order. */
export interface LayoutInputNode {
    id: string;
}

/** One directed edge between two node ids. */
export interface LayoutInputEdge {
    id: string;
    source: string;
    target: string;
}

/** The fixed tile every node occupies in layout (see TILE_W in drone-view.tsx). */
export interface LayoutTile {
    width: number;
    height: number;
}

export interface LayoutGraphInput {
    nodes: LayoutInputNode[];
    edges: LayoutInputEdge[];
    tile: LayoutTile;
    /** Width available for wrapped rows, in the same units as the tile (pane width / zoom). */
    wrapWidth: number;
    /** Horizontal gap between neighbouring tiles in a row's reading direction. */
    gapX?: number;
    /** Vertical gap between rows. */
    gapY?: number;
    /**
     * Reading direction: RIGHT (default) layers run left to right, each leading to the next.
     * DOWN layers run top to bottom instead — a node above the ones it leads to (the Atlas's
     * trees). `gapX`/`gapY` stay the canvas's horizontal/vertical gaps either way; the wrap
     * width still caps the drawing's width.
     */
    direction?: "RIGHT" | "DOWN";
}

export interface LayoutPoint {
    x: number;
    y: number;
}

export interface LayoutGraphResult {
    /** Top-left position per node id, in layout (flow) units. */
    positions: Record<string, LayoutPoint>;
    /** Wrapping band (row) index per node id, 0-based from the top row. */
    bands: Record<string, number>;
    /** Bend points per edge id given to the engine (loop edges have none). */
    bends: Record<string, LayoutPoint[]>;
    /** Edges held back from the engine as loop (back) edges, in model order. */
    loopEdgeIds: string[];
    width: number;
    height: number;
}

/** The slice of an ELK instance this module uses (elkjs, or a test double). */
export interface ElkLike {
    layout(graph: ElkGraphInput): Promise<ElkResult>;
}

interface ElkGraphInput {
    id: string;
    layoutOptions: Record<string, string>;
    children: { id: string; width: number; height: number }[];
    edges: { id: string; sources: string[]; targets: string[] }[];
}

interface ElkResult {
    width?: number;
    height?: number;
    children?: { id: string; x?: number; y?: number }[];
    edges?: {
        id: string;
        sections?: { startPoint: LayoutPoint; bendPoints?: LayoutPoint[]; endPoint: LayoutPoint }[];
    }[];
}

const DEFAULT_GAP_X = 48;
/** The margin the engine keeps around the whole drawing (its own default, written down so the wrap width can count it). */
export const ENGINE_PAD = 12;
const DEFAULT_GAP_Y = 24;

/**
 * Split edges into the acyclic skeleton the engine may see and the loop (back) edges
 * it must not. Depth-first from each start node in model order, following edges in
 * model order of their target: an edge to a node still on the DFS stack goes back
 * up the chain, so it is a loop edge. Deterministic for a given model order.
 */
export function splitLoopEdges(
    nodes: LayoutInputNode[],
    edges: LayoutInputEdge[],
): { skeleton: LayoutInputEdge[]; loopEdgeIds: string[] } {
    const known = new Set(nodes.map((n) => n.id));
    const modelIndex = new Map(nodes.map((n, i) => [n.id, i] as const));
    const usable = edges.filter((e) => known.has(e.source) && known.has(e.target));
    const bySource = new Map<string, LayoutInputEdge[]>();
    for (const e of usable) {
        const list = bySource.get(e.source);
        if (list) list.push(e);
        else bySource.set(e.source, [e]);
    }
    for (const list of bySource.values()) {
        list.sort((a, b) => (modelIndex.get(a.target) ?? 0) - (modelIndex.get(b.target) ?? 0));
    }

    const loopIds = new Set<string>();
    const state = new Map<string, "onstack" | "done">();
    const visit = (id: string): void => {
        state.set(id, "onstack");
        for (const e of bySource.get(id) ?? []) {
            const t = state.get(e.target);
            if (t === "onstack") {
                loopIds.add(e.id);
            } else if (t === undefined) {
                visit(e.target);
            }
        }
        state.set(id, "done");
    };
    for (const n of nodes) {
        if (!state.has(n.id)) visit(n.id);
    }

    return {
        skeleton: usable.filter((e) => !loopIds.has(e.id)),
        loopEdgeIds: usable.filter((e) => loopIds.has(e.id)).map((e) => e.id),
    };
}

/**
 * How many tiles a row holds in `wrapWidth`: the engine's margin on both sides comes off first, and a row of n tiles
 * is n tiles wide with n - 1 gaps (no gap after the last), so one column always fits fully, however narrow the pane.
 */
export function columnsFor(wrapWidth: number, tileWidth: number, gapX: number = DEFAULT_GAP_X): number {
    const usable = wrapWidth - 2 * ENGINE_PAD;
    return Math.max(1, Math.floor((usable + gapX) / (tileWidth + gapX)));
}

/**
 * How far past a column-count threshold the width must move before the count changes
 * (live reflow, report §6): about a scrollbar's width, so a scrollbar appearing or
 * disappearing at the threshold cannot flap the layout back and forth.
 */
export const WRAP_HYSTERESIS_PX = 20;

/** The smallest wrap width that yields `cols` columns (the inverse of `columnsFor`). */
export function wrapWidthForColumns(cols: number, tileWidth: number, gapX: number = DEFAULT_GAP_X): number {
    return 2 * ENGINE_PAD - gapX + cols * (tileWidth + gapX);
}

/**
 * The column count to lay out at: `columnsFor`, held at `current` until the width has
 * moved `margin` past a threshold — stepped only as far as the margins honestly allow:
 * up to the largest count whose threshold the width has passed by `margin`, down to the
 * smallest count whose band the width is within `margin` of (`current` 0: no count held yet).
 */
export function columnsWithHysteresis(
    wrapWidth: number,
    current: number,
    tileWidth: number,
    gapX: number = DEFAULT_GAP_X,
    margin: number = WRAP_HYSTERESIS_PX,
): number {
    const target = columnsFor(wrapWidth, tileWidth, gapX);
    if (current <= 0 || target === current) return target;
    let cols = current;
    if (target > current) {
        while (cols < target && wrapWidth >= wrapWidthForColumns(cols + 1, tileWidth, gapX) + margin) cols++;
    } else {
        while (cols > target && wrapWidth < wrapWidthForColumns(cols, tileWidth, gapX) - margin) cols--;
    }
    return cols;
}

/**
 * Room the engine leaves at each wrap boundary for the edge that turns back to the next
 * row, on top of the row gap (measured against the engine's own drawings: a wrapped
 * chain's rows sit about this much farther apart than tile-plus-gap).
 */
const WRAP_BEND_ROOM = 20;

/** The height a drawing of `rows` rows covers, in flow units (the box the tiles span). */
function estimatedHeight(rows: number, tileHeight: number, gapY: number): number {
    return rows * tileHeight + Math.max(0, rows - 1) * (gapY + WRAP_BEND_ROOM);
}

/** The width a drawing of `cols` columns covers, in flow units (the box the tiles span). */
function estimatedWidth(cols: number, tileWidth: number, gapX: number): number {
    return cols * tileWidth + Math.max(0, cols - 1) * gapX;
}

/**
 * The column count to ask for in a canvas of the given size: the width-chosen count,
 * raised while the drawing would still not fit the canvas HEIGHT at the minimum zoom
 * (a short canvas: the trigger strip wraps tall in a narrow pane and leaves the canvas
 * at its floor, so a one-column chain is cut in half while three shorter rows would
 * show whole). A raise never makes the drawing wider than the canvas at that zoom —
 * past that, extra columns only trade a vertical cut for a horizontal one, and the
 * canvas's own edge fade says the graph continues instead.
 */
export function columnsForCanvas(input: {
    nodeCount: number;
    widthCols: number;
    canvasWidth: number;
    canvasHeight: number;
    tileWidth: number;
    tileHeight: number;
    gapX?: number;
    gapY?: number;
    minZoom: number;
}): number {
    const { nodeCount, canvasWidth, canvasHeight, tileWidth, tileHeight, minZoom } = input;
    const gapX = input.gapX ?? DEFAULT_GAP_X;
    const gapY = input.gapY ?? DEFAULT_GAP_Y;
    let cols = Math.max(1, Math.min(input.widthCols, Math.max(1, nodeCount)));
    while (cols < nodeCount) {
        const rows = Math.ceil(nodeCount / cols);
        if (estimatedHeight(rows, tileHeight, gapY) * minZoom <= canvasHeight) break;
        if (estimatedWidth(cols + 1, tileWidth, gapX) * minZoom > canvasWidth) break;
        cols += 1;
    }
    return cols;
}

/** The width to hand the engine so it wraps to `cols` columns: the actual width clamped into that count's band. */
export function wrapWidthWithinColumns(
    wrapWidth: number,
    cols: number,
    tileWidth: number,
    gapX: number = DEFAULT_GAP_X,
): number {
    const lo = wrapWidthForColumns(cols, tileWidth, gapX);
    const hi = wrapWidthForColumns(cols + 1, tileWidth, gapX) - 1;
    return Math.min(hi, Math.max(lo, wrapWidth));
}

/**
 * The aspect-ratio target that makes the engine wrap to about the wanted column count:
 * the intended drawing's own ratio (intended columns by rows, pads and gaps included),
 * so the target does not drift with where the pane sits inside the count's band.
 */
function aspectRatioFor(input: LayoutGraphInput, gapX: number, gapY: number): number {
    const { nodes, tile, wrapWidth } = input;
    if (wrapWidth <= 0 || nodes.length === 0) return 100;
    const cols = columnsFor(wrapWidth, tile.width, gapX);
    const rows = Math.ceil(nodes.length / cols);
    const intendedWidth = cols * tile.width + Math.max(0, cols - 1) * gapX + 2 * ENGINE_PAD;
    const intendedHeight = rows * tile.height + Math.max(0, rows - 1) * gapY + 2 * ENGINE_PAD;
    const ratio = intendedWidth / Math.max(1, intendedHeight);
    return Math.min(100, Math.max(0.05, ratio));
}

/** Lay out one acyclic skeleton with ELK and map the result back to ids. */
export async function layoutGraph(elk: ElkLike, input: LayoutGraphInput): Promise<LayoutGraphResult> {
    const gapX = input.gapX ?? DEFAULT_GAP_X;
    const gapY = input.gapY ?? DEFAULT_GAP_Y;
    // DOWN turns the layers: neighbours within a layer now stand side by side (the horizontal
    // gap), and the layers stack downward (the vertical one). RIGHT is the canvas's own shape.
    const down = input.direction === "DOWN";
    const { skeleton, loopEdgeIds } = splitLoopEdges(input.nodes, input.edges);
    const result = await elk.layout({
        id: "root",
        layoutOptions: {
            "elk.algorithm": "layered",
            "elk.direction": down ? "DOWN" : "RIGHT",
            "elk.edgeRouting": "ORTHOGONAL",
            "elk.padding": `[top=${ENGINE_PAD},left=${ENGINE_PAD},bottom=${ENGINE_PAD},right=${ENGINE_PAD}]`,
            "elk.spacing.nodeNode": String(down ? gapX : gapY),
            "elk.layered.spacing.nodeNodeBetweenLayers": String(down ? gapY : gapX),
            "elk.layered.wrapping.strategy": "MULTI_EDGE",
            "elk.layered.considerModelOrder.strategy": "NODES_AND_EDGES",
            "elk.layered.cycleBreaking.strategy": "MODEL_ORDER",
            "elk.aspectRatio": String(aspectRatioFor(input, gapX, gapY)),
        },
        children: input.nodes.map((n) => ({ id: n.id, width: input.tile.width, height: input.tile.height })),
        edges: skeleton.map((e) => ({ id: e.id, sources: [e.source], targets: [e.target] })),
    });

    // The engine leaves room at the left of a wrapped drawing for the edges that turn back to the next row (about 58 px
    // on top of its margin), which pushed a narrow pane's one column past its right edge. Slide the drawing back to the
    // margin so the wrap width is the width the tiles take.
    const children = result.children ?? [];
    const slideX = children.length ? ENGINE_PAD - Math.min(...children.map((c) => c.x ?? 0)) : 0;
    const slideY = children.length ? ENGINE_PAD - Math.min(...children.map((c) => c.y ?? 0)) : 0;
    const positions: Record<string, LayoutPoint> = {};
    for (const c of children) {
        positions[c.id] = { x: (c.x ?? 0) + slideX, y: (c.y ?? 0) + slideY };
    }

    // Bands are the distinct rows the engine produced, clustered by y (rows share a y).
    const bands: Record<string, number> = {};
    const rowYs = [...new Set(Object.values(positions).map((p) => p.y))].sort((a, b) => a - b);
    const bandOfY = new Map<number, number>();
    let band = -1;
    let lastY = Number.NEGATIVE_INFINITY;
    for (const y of rowYs) {
        if (y - lastY > input.tile.height / 2) band += 1;
        bandOfY.set(y, band);
        lastY = y;
    }
    for (const [id, p] of Object.entries(positions)) {
        bands[id] = bandOfY.get(p.y) ?? 0;
    }

    const bends: Record<string, LayoutPoint[]> = {};
    for (const e of result.edges ?? []) {
        const section = e.sections?.[0];
        if (!section) continue;
        bends[e.id] = [section.startPoint, ...(section.bendPoints ?? []), section.endPoint].map((p) => ({ x: p.x + slideX, y: p.y + slideY }));
    }

    return {
        positions,
        bands,
        bends,
        loopEdgeIds,
        width: Math.max(0, (result.width ?? 0) + slideX),
        height: Math.max(0, (result.height ?? 0) + slideY),
    };
}
