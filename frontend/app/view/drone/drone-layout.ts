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

/** The aspect-ratio target that makes the engine wrap to about the wanted column count. */
function aspectRatioFor(input: LayoutGraphInput, gapX: number, gapY: number): number {
    const { nodes, tile, wrapWidth } = input;
    if (wrapWidth <= 0 || nodes.length === 0) return 100;
    const pitchX = tile.width + gapX;
    const cols = Math.max(1, Math.floor(wrapWidth / pitchX));
    const rows = Math.ceil(nodes.length / cols);
    const targetHeight = rows * tile.height + Math.max(0, rows - 1) * gapY;
    const ratio = wrapWidth / Math.max(1, targetHeight);
    return Math.min(100, Math.max(0.2, ratio));
}

/** Lay out one acyclic skeleton with ELK and map the result back to ids. */
export async function layoutGraph(elk: ElkLike, input: LayoutGraphInput): Promise<LayoutGraphResult> {
    const gapX = input.gapX ?? DEFAULT_GAP_X;
    const gapY = input.gapY ?? DEFAULT_GAP_Y;
    const { skeleton, loopEdgeIds } = splitLoopEdges(input.nodes, input.edges);
    const result = await elk.layout({
        id: "root",
        layoutOptions: {
            "elk.algorithm": "layered",
            "elk.direction": "RIGHT",
            "elk.edgeRouting": "ORTHOGONAL",
            "elk.spacing.nodeNode": String(gapY),
            "elk.layered.spacing.nodeNodeBetweenLayers": String(gapX),
            "elk.layered.wrapping.strategy": "MULTI_EDGE",
            "elk.layered.considerModelOrder.strategy": "NODES_AND_EDGES",
            "elk.layered.cycleBreaking.strategy": "MODEL_ORDER",
            "elk.aspectRatio": String(aspectRatioFor(input, gapX, gapY)),
        },
        children: input.nodes.map((n) => ({ id: n.id, width: input.tile.width, height: input.tile.height })),
        edges: skeleton.map((e) => ({ id: e.id, sources: [e.source], targets: [e.target] })),
    });

    const positions: Record<string, LayoutPoint> = {};
    for (const c of result.children ?? []) {
        positions[c.id] = { x: c.x ?? 0, y: c.y ?? 0 };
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
        bends[e.id] = [section.startPoint, ...(section.bendPoints ?? []), section.endPoint].map((p) => ({ x: p.x, y: p.y }));
    }

    return {
        positions,
        bands,
        bends,
        loopEdgeIds,
        width: result.width ?? 0,
        height: result.height ?? 0,
    };
}
