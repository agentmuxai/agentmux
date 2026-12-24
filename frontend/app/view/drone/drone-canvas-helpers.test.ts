// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The drawn edge geometry: a settled Auto layout's bends (with the real ports
// substituted for the engine's mid-height attachments), the loop-edge channel
// arc, and the lane assignment that keeps parallel loop arcs apart.

import { describe, expect, it } from "vitest";

import { edgeDrawPoints, loopEdgeLanes, lowestTileBottom, polylinePathD } from "./drone-canvas-helpers";
import type { FlowEdge, FlowNode } from "./drone-types";

const node = (id: string): FlowNode => ({ id, position: { x: 0, y: 0 }, data: { kind: "agent" } });
const edge = (id: string, source: string, target: string): FlowEdge => ({ id, source, target });

describe("edgeDrawPoints with bends", () => {
    it("draws a straight edge port to port, collapsing the engine's two endpoints", () => {
        // The engine attaches at tile mid-height (y + 38); the ports sit at y + 26.
        const bends = [
            { x: 156, y: 50 },
            { x: 204, y: 50 },
        ];
        expect(edgeDrawPoints(edge("e0", "a", "b"), node("a"), node("b"), { x: 12, y: 12 }, { x: 204, y: 12 }, { bends })).toEqual([
            { x: 156, y: 38 },
            { x: 204, y: 38 },
        ]);
    });

    it("keeps a row-turn edge's gutter bends and meets the real ports", () => {
        const bends = [
            { x: 540, y: 50 },
            { x: 598, y: 50 },
            { x: 598, y: 108 },
            { x: -46, y: 108 },
            { x: -46, y: 167 },
            { x: 12, y: 167 },
        ];
        const points = edgeDrawPoints(edge("e2", "n2", "n3"), node("n2"), node("n3"), { x: 396, y: 12 }, { x: 12, y: 129 }, { bends })!;
        expect(points[0]).toEqual({ x: 540, y: 38 });
        expect(points.at(-1)).toEqual({ x: 12, y: 155 });
        expect(points.slice(1, -1)).toEqual(bends.slice(1, -1));
    });

    it("falls back (null) with no bends or a degenerate single point", () => {
        const e = edge("e0", "a", "b");
        expect(edgeDrawPoints(e, node("a"), node("b"), { x: 0, y: 0 }, { x: 192, y: 0 }, {})).toBeNull();
        expect(edgeDrawPoints(e, node("a"), node("b"), { x: 0, y: 0 }, { x: 192, y: 0 }, { bends: [{ x: 144, y: 38 }] })).toBeNull();
    });

    it("leaves no doubled points where a bend lands on a port", () => {
        const bends = [
            { x: 156, y: 38 },
            { x: 204, y: 38 },
        ];
        const points = edgeDrawPoints(edge("e0", "a", "b"), node("a"), node("b"), { x: 12, y: 12 }, { x: 204, y: 12 }, { bends })!;
        expect(points).toEqual([
            { x: 156, y: 38 },
            { x: 204, y: 38 },
        ]);
    });
});

describe("lowestTileBottom", () => {
    it("is the true maximum tile bottom, even when every tile sits above y = 0", () => {
        // Shared by the render and by Fit: a clamp at 0 here would frame a loop
        // channel the render draws below a negative bottom (Manual at negative y).
        expect(lowestTileBottom([{ x: 0, y: -200 }, { x: 0, y: -120 }], 76)).toBe(-44);
        expect(lowestTileBottom([{ x: 0, y: 12 }, { x: 0, y: -5 }], 76)).toBe(88);
        expect(lowestTileBottom([], 76)).toBe(0);
    });
});

describe("edgeDrawPoints for a loop edge", () => {
    // A drawing whose lowest tile bottom is y = 88: channels run below it, so a
    // lane's channel and risers stay in the gutters whatever row the edge spans.
    const BOTTOM = 88;

    it("arcs below the drawing, down the right gap and up the left, into the target port", () => {
        const points = edgeDrawPoints(edge("loop", "c", "a"), node("c"), node("a"), { x: 396, y: 12 }, { x: 12, y: 12 }, { lane: 0, drawingBottomY: BOTTOM })!;
        expect(points).toEqual([
            { x: 540, y: 38 },
            { x: 568, y: 38 },
            { x: 568, y: 116 },
            { x: -16, y: 116 },
            { x: -16, y: 38 },
            { x: 12, y: 38 },
        ]);
    });

    it("runs each further lane's channel deeper, risers stepping out inside the column gap", () => {
        const points = edgeDrawPoints(edge("loop", "c", "a"), node("c"), node("a"), { x: 396, y: 12 }, { x: 12, y: 12 }, { lane: 1, drawingBottomY: BOTTOM })!;
        expect(points[2]).toEqual({ x: 572, y: 132 });
        expect(points[3]).toEqual({ x: -20, y: 132 });
        const lane2 = edgeDrawPoints(edge("loop", "c", "a"), node("c"), node("a"), { x: 396, y: 12 }, { x: 12, y: 12 }, { lane: 2, drawingBottomY: BOTTOM })!;
        expect(lane2[2]).toEqual({ x: 576, y: 148 });
        expect(lane2[3]).toEqual({ x: -24, y: 148 });
        const lane3 = edgeDrawPoints(edge("loop", "c", "a"), node("c"), node("a"), { x: 396, y: 12 }, { x: 12, y: 12 }, { lane: 3, drawingBottomY: BOTTOM })!;
        expect(lane3[2]).toEqual({ x: 580, y: 164 });
        expect(lane3[3]).toEqual({ x: -28, y: 164 });
    });

    it("caps the riser inset inside the gap at lane 4, lanes beyond sharing that riser x", () => {
        const lane4 = edgeDrawPoints(edge("loop", "c", "a"), node("c"), node("a"), { x: 396, y: 12 }, { x: 12, y: 12 }, { lane: 4, drawingBottomY: BOTTOM })!;
        expect(lane4[2]).toEqual({ x: 584, y: 180 });
        expect(lane4[3]).toEqual({ x: -32, y: 180 });
        const lane5 = edgeDrawPoints(edge("loop", "c", "a"), node("c"), node("a"), { x: 396, y: 12 }, { x: 12, y: 12 }, { lane: 5, drawingBottomY: BOTTOM })!;
        expect(lane5[2]).toEqual({ x: 584, y: 196 });
        expect(lane5[3]).toEqual({ x: -32, y: 196 });
    });

    it("loops a self-edge under its own tile", () => {
        const points = edgeDrawPoints(edge("self", "a", "a"), node("a"), node("a"), { x: 12, y: 12 }, { x: 12, y: 12 }, { lane: 0, drawingBottomY: BOTTOM })!;
        expect(points[0]).toEqual({ x: 156, y: 38 });
        expect(points.at(-1)).toEqual({ x: 12, y: 38 });
        expect(Math.max(...points.map((p) => p.y))).toBe(116);
    });

    it("ignores bends: a loop edge never reaches the engine", () => {
        const points = edgeDrawPoints(edge("loop", "c", "a"), node("c"), node("a"), { x: 396, y: 12 }, { x: 12, y: 12 }, {
            bends: [{ x: 0, y: 0 }, { x: 9, y: 9 }],
            lane: 0,
            drawingBottomY: BOTTOM,
        })!;
        expect(points[0]).toEqual({ x: 540, y: 38 });
    });
});

describe("loopEdgeLanes", () => {
    const graph = (edges: FlowEdge[]) => ({ nodes: ["a", "b", "c", "d"].map(node), edges });

    it("lanes the back edges in model order and leaves forward edges out", () => {
        const lanes = loopEdgeLanes(
            graph([edge("ab", "a", "b"), edge("bc", "b", "c"), edge("cd", "c", "d"), edge("da", "d", "a"), edge("db", "d", "b")]),
        );
        expect(lanes.get("da")).toBe(0);
        expect(lanes.get("db")).toBe(1);
        expect(lanes.has("ab")).toBe(false);
    });

    it("is empty for an acyclic graph", () => {
        expect(loopEdgeLanes(graph([edge("ab", "a", "b"), edge("bc", "b", "c")])).size).toBe(0);
    });
});

describe("polylinePathD", () => {
    it("joins points with straight segments", () => {
        expect(polylinePathD([{ x: 1, y: 2 }, { x: 3, y: 4 }, { x: 3, y: 9 }])).toBe("M 1 2 L 3 4 L 3 9");
    });
});
