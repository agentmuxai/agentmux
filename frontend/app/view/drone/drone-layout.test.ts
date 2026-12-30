// Copyright 2026, AgentMux Corp.
//
// The layout core on fixture graphs: a long chain wraps into reading-order rows, a
// branch and join stay in flow order, a loop edge is held back from the engine and
// flagged, and a 200-node chain lays out completely and deterministically. Runs the
// real elkjs in Node (the worker uses the same bundled build in the browser).

import ELK from "elkjs/lib/elk.bundled.js";
import { describe, expect, it } from "vitest";

import {
    columnsFor,
    columnsForCanvas,
    columnsWithHysteresis,
    ENGINE_PAD,
    layoutGraph,
    splitLoopEdges,
    WRAP_HYSTERESIS_PX,
    wrapWidthForColumns,
    wrapWidthWithinColumns,
    type LayoutGraphInput,
} from "./drone-layout";

const elk = new ELK();

const TILE = { width: 144, height: 120 };

function chain(n: number, prefix = "n"): LayoutGraphInput {
    return {
        nodes: Array.from({ length: n }, (_, i) => ({ id: `${prefix}${i}` })),
        edges: Array.from({ length: n - 1 }, (_, i) => ({ id: `e${i}`, source: `${prefix}${i}`, target: `${prefix}${i + 1}` })),
        tile: TILE,
        wrapWidth: 640,
    };
}

/** Node ids sorted by (band, x): the order a reader meets them on screen. */
function readingOrder(input: LayoutGraphInput, result: Awaited<ReturnType<typeof layoutGraph>>): string[] {
    return input.nodes
        .map((n) => n.id)
        .sort((a, b) => {
            const pa = result.positions[a];
            const pb = result.positions[b];
            return (result.bands[a] ?? 0) - (result.bands[b] ?? 0) || pa.x - pb.x || pa.y - pb.y;
        });
}

describe("layoutGraph", () => {
    it("wraps a 12-step chain into reading-order rows inside the wrap width", async () => {
        const input = chain(12);
        const result = await layoutGraph(elk, input);
        expect(Object.keys(result.positions)).toHaveLength(12);
        expect(result.loopEdgeIds).toEqual([]);
        // Reading the wrapped rows left to right, top to bottom, meets the steps in order.
        expect(readingOrder(input, result)).toEqual(input.nodes.map((n) => n.id));
        const bands = new Set(Object.values(result.bands));
        expect(bands.size).toBeGreaterThanOrEqual(3);
        // Every tile sits inside the wrap width (small tolerance: the aspect ratio is a target).
        for (const p of Object.values(result.positions)) {
            expect(p.x).toBeGreaterThanOrEqual(0);
            expect(p.x + TILE.width).toBeLessThanOrEqual(input.wrapWidth * 1.1);
        }
        expect(result.width).toBeGreaterThan(0);
        expect(result.height).toBeGreaterThan(0);
    });

    it("keeps a branch and join in flow order", async () => {
        const input: LayoutGraphInput = {
            nodes: [{ id: "n0" }, { id: "b1" }, { id: "b2" }, { id: "n3" }],
            edges: [
                { id: "x1", source: "n0", target: "b1" },
                { id: "x2", source: "b1", target: "n3" },
                { id: "x3", source: "n0", target: "b2" },
                { id: "x4", source: "b2", target: "n3" },
            ],
            tile: TILE,
            wrapWidth: 2000,
        };
        const result = await layoutGraph(elk, input);
        expect(result.loopEdgeIds).toEqual([]);
        expect(Object.keys(result.positions)).toHaveLength(4);
        // Unwrapped, the layered drawing puts the join in the last column, past both branches.
        expect(result.positions["n0"].x).toBeLessThan(result.positions["b1"].x);
        expect(result.positions["b1"].x).toBeLessThan(result.positions["n3"].x);
        expect(result.positions["b2"].x).toBeLessThan(result.positions["n3"].x);
        expect(readingOrder(input, result)[0]).toBe("n0");
        expect(result.bends["x1"]).toBeDefined();
        expect(result.bends["x4"]).toBeDefined();
    });

    it("holds a loop (back) edge back from the engine and flags it", async () => {
        const input = chain(6);
        input.edges.push({ id: "loop", source: "n5", target: "n2" });
        const result = await layoutGraph(elk, input);
        expect(result.loopEdgeIds).toEqual(["loop"]);
        expect(result.bends["loop"]).toBeUndefined();
        expect(Object.keys(result.positions)).toHaveLength(6);
        expect(readingOrder(input, result)).toEqual(input.nodes.map((n) => n.id));
    });

    it("lays out a For each shape (fan out, fan in) with no loop edges flagged", async () => {
        const input: LayoutGraphInput = {
            nodes: [{ id: "start" }, { id: "foreach" }, { id: "body1" }, { id: "body2" }, { id: "join" }, { id: "end" }],
            edges: [
                { id: "f1", source: "start", target: "foreach" },
                { id: "f2", source: "foreach", target: "body1" },
                { id: "f3", source: "foreach", target: "body2" },
                { id: "f4", source: "body1", target: "join" },
                { id: "f5", source: "body2", target: "join" },
                { id: "f6", source: "join", target: "end" },
            ],
            tile: TILE,
            wrapWidth: 640,
        };
        const result = await layoutGraph(elk, input);
        expect(result.loopEdgeIds).toEqual([]);
        expect(Object.keys(result.positions)).toHaveLength(6);
        // The fan-out/fan-in shape wraps into bands of its own; what must hold is that
        // every node is placed and the flow still starts at "start".
        expect(readingOrder(input, result)[0]).toBe("start");
        expect(result.bends["f2"]).toBeDefined();
        expect(result.bends["f5"]).toBeDefined();
    });

    it("lays out 200 chained nodes completely and deterministically", async () => {
        const input = chain(200);
        const first = await layoutGraph(elk, input);
        const second = await layoutGraph(elk, input);
        expect(Object.keys(first.positions)).toHaveLength(200);
        expect(new Set(Object.values(first.bands)).size).toBeGreaterThanOrEqual(5);
        expect(readingOrder(input, first)).toEqual(input.nodes.map((n) => n.id));
        expect(second).toEqual(first);
    });

    it("does not wrap when the width is unbounded", async () => {
        const input = chain(5);
        input.wrapWidth = 0;
        const result = await layoutGraph(elk, input);
        expect(new Set(Object.values(result.bands)).size).toBe(1);
        expect(readingOrder(input, result)).toEqual(input.nodes.map((n) => n.id));
    });

    it("lays a tree downward when DOWN is asked: a lead stands above its reports", async () => {
        const input: LayoutGraphInput = {
            nodes: [{ id: "lead" }, { id: "r1" }, { id: "r2" }, { id: "r3" }],
            edges: [
                { id: "e0", source: "lead", target: "r1" },
                { id: "e1", source: "lead", target: "r2" },
                { id: "e2", source: "lead", target: "r3" },
            ],
            tile: TILE,
            // A bounded width: unbounded, the engine's wide aspect target flows the layer into one
            // row instead (its wide-pane shape), which is not the downward tree asked for here.
            wrapWidth: 400,
            direction: "DOWN",
        };
        const result = await layoutGraph(elk, input);
        const lead = result.positions.lead;
        for (const id of ["r1", "r2", "r3"]) {
            expect(result.positions[id].y).toBeGreaterThan(lead.y + TILE.height / 2);
            expect(result.bands[id]).toBeGreaterThan(result.bands.lead);
        }
        // The reports share one layer: one band below the lead's.
        expect(result.bands.r1).toBe(result.bands.lead + 1);
        expect(result.bands.r2).toBe(result.bands.r1);
        expect(result.bands.r3).toBe(result.bands.r1);
    });
});

describe("splitLoopEdges", () => {
    it("flags each back edge and self-loop, in model order, and keeps the skeleton acyclic", () => {
        const nodes = [{ id: "a" }, { id: "b" }, { id: "c" }, { id: "d" }];
        const edges = [
            { id: "ab", source: "a", target: "b" },
            { id: "bc", source: "b", target: "c" },
            { id: "ca", source: "c", target: "a" },
            { id: "cd", source: "c", target: "d" },
            { id: "dc", source: "d", target: "c" },
            { id: "self", source: "b", target: "b" },
            { id: "ghost", source: "c", target: "missing" },
        ];
        const { skeleton, loopEdgeIds } = splitLoopEdges(nodes, edges);
        expect(loopEdgeIds).toEqual(["ca", "dc", "self"]);
        expect(skeleton.map((e) => e.id)).toEqual(["ab", "bc", "cd"]);
    });

    it("keeps parallel forward edges and drops edges to unknown nodes", () => {
        const nodes = [{ id: "a" }, { id: "b" }];
        const edges = [
            { id: "p1", source: "a", target: "b" },
            { id: "p2", source: "a", target: "b" },
            { id: "gone", source: "missing", target: "b" },
        ];
        const { skeleton, loopEdgeIds } = splitLoopEdges(nodes, edges);
        expect(loopEdgeIds).toEqual([]);
        expect(skeleton.map((e) => e.id)).toEqual(["p1", "p2"]);
    });
});

describe("columnsFor and the engine's margin", () => {
    it("counts n tiles and n - 1 gaps, inside the margin on both sides", () => {
        expect(columnsFor(168, 144)).toBe(1);
        expect(columnsFor(100, 144)).toBe(1);
        expect(columnsFor(2 * ENGINE_PAD + 2 * 144 + 48, 144)).toBe(2);
        expect(columnsFor(2 * ENGINE_PAD + 2 * 144 + 47, 144)).toBe(1);
    });

    it("holds the column count until the width moves a margin past the threshold, both ways", () => {
        // 144px tiles, 48px gap: 3 columns plainly start at wrapWidthForColumns(3).
        const threshold3 = wrapWidthForColumns(3, 144);
        expect(columnsFor(threshold3, 144)).toBe(3);
        expect(columnsFor(threshold3 - 1, 144)).toBe(2);
        // Growing: inside the margin past the threshold the count holds at 2.
        expect(columnsWithHysteresis(threshold3, 2, 144)).toBe(2);
        expect(columnsWithHysteresis(threshold3 + WRAP_HYSTERESIS_PX - 1, 2, 144)).toBe(2);
        expect(columnsWithHysteresis(threshold3 + WRAP_HYSTERESIS_PX, 2, 144)).toBe(3);
        // Shrinking: the count holds at 3 until the width is a margin below its band's low edge.
        expect(columnsWithHysteresis(threshold3 - 1, 3, 144)).toBe(3);
        expect(columnsWithHysteresis(threshold3 - WRAP_HYSTERESIS_PX, 3, 144)).toBe(3);
        expect(columnsWithHysteresis(threshold3 - WRAP_HYSTERESIS_PX - 1, 3, 144)).toBe(2);
        // No count held yet: the plain count.
        expect(columnsWithHysteresis(threshold3, 0, 144)).toBe(3);
        // A jump across several thresholds steps only as far as the margins allow: past
        // 3 columns' margin but not 4's, the count is 3 — not held at 2, not jumped to 4.
        expect(columnsWithHysteresis(wrapWidthForColumns(4, 144) + WRAP_HYSTERESIS_PX - 1, 2, 144)).toBe(3);
        expect(columnsWithHysteresis(wrapWidthForColumns(4, 144) + WRAP_HYSTERESIS_PX, 2, 144)).toBe(4);
        // Shrinking across several: within a margin of 3's band, the count stops at 3.
        expect(columnsWithHysteresis(threshold3 - 1, 4, 144)).toBe(3);
        expect(columnsWithHysteresis(threshold3 - WRAP_HYSTERESIS_PX - 1, 4, 144)).toBe(2);
        // A width inside the held count's band never changes it.
        expect(columnsWithHysteresis(wrapWidthForColumns(2, 144) + 10, 2, 144)).toBe(2);
    });

    it("clamps the engine's wrap width into the held count's band", () => {
        // Held at 2 while the pane is already wide enough for 3 plainly: ask at the band's top.
        expect(wrapWidthWithinColumns(600, 2, 144)).toBe(wrapWidthForColumns(3, 144) - 1);
        expect(columnsFor(wrapWidthWithinColumns(600, 2, 144), 144)).toBe(2);
        // Held at 3 while the pane dipped below: ask at the band's bottom.
        expect(wrapWidthWithinColumns(500, 3, 144)).toBe(wrapWidthForColumns(3, 144));
        expect(columnsFor(wrapWidthWithinColumns(500, 3, 144), 144)).toBe(3);
        // Inside the band the width passes through untouched.
        expect(wrapWidthWithinColumns(500, 2, 144)).toBe(500);
    });

    it("raises the column count when a short canvas cannot show the drawing at the minimum zoom", () => {
        const base = { tileWidth: 144, tileHeight: 76, minZoom: 0.2 };
        // A 12-chain in a 161x128 canvas (the floor a narrow pane's wrapped trigger strip
        // leaves): one column is cut in half at zoom 0.2, three rows of four show whole.
        expect(columnsForCanvas({ ...base, nodeCount: 12, widthCols: 1, canvasWidth: 161, canvasHeight: 128 })).toBe(3);
        // The same chain in a tall canvas keeps the width-chosen count.
        expect(columnsForCanvas({ ...base, nodeCount: 12, widthCols: 1, canvasWidth: 161, canvasHeight: 640 })).toBe(1);
        // Two columns already fit a 163px-tall canvas at the minimum zoom: no raise.
        expect(columnsForCanvas({ ...base, nodeCount: 12, widthCols: 2, canvasWidth: 373, canvasHeight: 163 })).toBe(2);
        // At 128px tall they do not: raise to three.
        expect(columnsForCanvas({ ...base, nodeCount: 12, widthCols: 2, canvasWidth: 373, canvasHeight: 128 })).toBe(3);
        // A short chain fits one column even in the short canvas.
        expect(columnsForCanvas({ ...base, nodeCount: 4, widthCols: 1, canvasWidth: 161, canvasHeight: 128 })).toBe(1);
    });

    it("never raises past what the canvas width fits at the minimum zoom", () => {
        const base = { tileWidth: 144, tileHeight: 76, minZoom: 0.2 };
        // 90px wide: three columns (540 flow px) would be 108px at zoom 0.2 — past the
        // canvas — so the raise stops at two, and the height cut (plus the edge fade) stands.
        expect(columnsForCanvas({ ...base, nodeCount: 12, widthCols: 1, canvasWidth: 90, canvasHeight: 128 })).toBe(2);
    });

    it("still wraps to one column at the top of the one-column band, however tall the chain", async () => {
        // 339px is the widest pane that plainly gives one column. One column means one x for
        // all: the drawing's height must not push the engine to two columns at any chain length.
        for (const n of [12, 20]) {
            const nodes = Array.from({ length: n }, (_, i) => ({ id: `n${i}` }));
            const edges = nodes.slice(1).map((node, i) => ({ id: `e${i}`, source: `n${i}`, target: node.id }));
            const out = await layoutGraph(new ELK(), { nodes, edges, tile: { width: 144, height: 76 }, wrapWidth: 339 });
            expect(new Set(Object.values(out.positions).map((p) => p.x)).size).toBe(1);
        }
    });

    it("lays one column inside a 168 px pane, margin included", async () => {
        const nodes = ["a", "b", "c"].map((id) => ({ id }));
        const edges = [
            { id: "e1", source: "a", target: "b" },
            { id: "e2", source: "b", target: "c" },
        ];
        const out = await layoutGraph(new ELK(), { nodes, edges, tile: { width: 144, height: 76 }, wrapWidth: 168 });
        for (const p of Object.values(out.positions)) {
            expect(p.x).toBeGreaterThanOrEqual(ENGINE_PAD);
            expect(p.x + 144 + ENGINE_PAD).toBeLessThanOrEqual(168);
        }
    });
});
