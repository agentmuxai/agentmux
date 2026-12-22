// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The engine's answers becoming an AtlasLayout (atlas-layout-engine.ts): a region relative to its own
 * top left, a report the engine wrapped more than one band below its lead taking the wrapped route, a
 * taller node (one listing its tasks) keeping its height, and the machine picture packing each host's
 * agents together — a line to a lead on another host placing nothing, as it did in the synchronous layout.
 */

import { describe, expect, it } from "vitest";
import { buildAtlasGraph, type AtlasAgent, type AtlasMachine } from "./atlas-graph";
import {
    countLineCrossings,
    engineMachineLayout,
    engineRegionLayout,
    engineSeatLayout,
    engineTileHeight,
    heightsDigest,
    pickAtlasCandidate,
} from "./atlas-layout-engine";
import { fitScale, layoutBySeat, layoutBySeatStacked, NODE_H, NODE_W, gapsAt, type AtlasLayout } from "./atlas-layout";
import type { AtlasGraph } from "./atlas-graph";
import type { LayoutGraphResult } from "../drone/drone-layout";

function result(positions: Record<string, { x: number; y: number }>, bands: Record<string, number>): LayoutGraphResult {
    return { positions, bands, bends: {}, loopEdgeIds: [], width: 0, height: 0 };
}

const machine = (key: string): AtlasMachine => ({ key, title: key, badge: "LAN", platform: null, stale: false, seenAtMs: null });

function agent(name: string, m: string, leadId: string | null = null): AtlasAgent {
    return {
        key: `${m}/${name}`,
        name,
        provider: "claude",
        state: "idle",
        line: null,
        machine: m,
        agentId: `id-${name}`,
        seat: leadId === null ? null : { role: "specialist", qualifier: null, lead: { id: leadId, name: "" }, area: "" },
        contextTokens: null,
        currentTool: null,
        blockId: null,
        runtimeId: null,
        remote: m !== "local",
        stale: false,
    };
}

describe("engineRegionLayout", () => {
    it("shifts the engine's margin off, sizes to the tiles, and keeps a taller node's height", () => {
        const laid = engineRegionLayout(
            result({ lead: { x: 12, y: 30 }, a: { x: 12, y: 120 }, b: { x: 200, y: 120 } }, { lead: 0, a: 1, b: 1 }),
            [
                { from: "lead", to: "a", kind: "lead" },
                { from: "lead", to: "b", kind: "lead" },
            ],
            new Map([["a", 90]])
        );
        expect(laid.nodes.get("lead")).toEqual({ x: 0, y: 0 });
        expect(laid.nodes.get("a")).toEqual({ x: 0, y: 90, h: 90 });
        expect(laid.nodes.get("b")).toEqual({ x: 188, y: 90 });
        expect(laid.w).toBe(188 + NODE_W);
        expect(laid.h).toBe(90 + 90);
        expect(laid.wrapped.size).toBe(0);
    });

    it("marks a report wrapped past the band under its lead, and one flowed into its lead's own band", () => {
        const laid = engineRegionLayout(
            result(
                { lead: { x: 12, y: 12 }, near: { x: 12, y: 100 }, far: { x: 12, y: 400 }, side: { x: 300, y: 12 } },
                { lead: 0, near: 1, far: 3, side: 0 }
            ),
            [
                { from: "lead", to: "near", kind: "lead" },
                { from: "lead", to: "far", kind: "lead" },
                { from: "lead", to: "side", kind: "lead" },
            ],
            new Map()
        );
        expect(laid.wrapped.get("far")).toBe("lead");
        expect(laid.wrapped.get("side")).toBe("lead");
        expect(laid.wrapped.has("near")).toBe(false);
    });

    it("is empty for an empty result", () => {
        const laid = engineRegionLayout(result({}, {}), [], new Map());
        expect(laid).toEqual({ nodes: new Map(), w: 0, h: 0, wrapped: new Map() });
    });
});

describe("engineSeatLayout", () => {
    it("pads the one picture round", () => {
        const laid = engineSeatLayout(result({ lead: { x: 12, y: 12 }, a: { x: 12, y: 100 } }, { lead: 0, a: 1 }), [{ from: "lead", to: "a", kind: "lead" }], new Map());
        const pad = gapsAt(1).pad;
        expect(laid.nodes.get("lead")).toEqual({ x: pad, y: pad });
        expect(laid.width).toBe(NODE_W + pad * 2);
        expect(laid.height).toBe(88 + NODE_H + pad * 2);
        expect(laid.gaps).toEqual(gapsAt(1));
    });
});

describe("engineMachineLayout", () => {
    it("keeps each host's agents inside its own box, and a cross-host line places and wraps nothing", () => {
        const graph = buildAtlasGraph(
            [machine("local"), machine("lab")],
            [
                agent("Lead", "local"),
                agent("Ann", "local", "id-Lead"),
                agent("Bea", "lab"),
                agent("Cal", "lab", "id-Bea"),
                // Cal also reports to a lead on the other host (its seat's primary lead is Bea's id, so
                // the cross-host line is made with a second graph edge below).
            ]
        );
        graph.edges.push({ from: "local/Lead", to: "lab/Cal", kind: "lead" });
        const laid = engineMachineLayout(
            graph,
            new Map([
                ["local", result({ "local/Lead": { x: 12, y: 12 }, "local/Ann": { x: 12, y: 100 } }, { "local/Lead": 0, "local/Ann": 1 })],
                ["lab", result({ "lab/Bea": { x: 12, y: 12 }, "lab/Cal": { x: 12, y: 100 } }, { "lab/Bea": 0, "lab/Cal": 1 })],
            ]),
            { w: 1200, h: 800 },
            new Map()
        );
        expect(laid.nodes.size).toBe(4);
        expect(laid.regions.map((r) => r.key)).toEqual(["local", "lab"]);
        for (const box of laid.regions) {
            for (const key of laid.nodes.keys()) {
                if (!key.startsWith(`${box.key}/`)) continue;
                const p = laid.nodes.get(key)!;
                expect(p.x).toBeGreaterThanOrEqual(box.x);
                expect(p.y).toBeGreaterThanOrEqual(box.y);
                expect(p.x + NODE_W).toBeLessThanOrEqual(box.x + box.w);
                expect(p.y + NODE_H).toBeLessThanOrEqual(box.y + box.h);
            }
        }
        expect(laid.wrapped.has("lab/Cal")).toBe(false);
    });
});

const lineGraph: AtlasGraph = { regions: [], edges: [{ from: "lead", to: "report", kind: "lead" }], alsoEdges: [] };

function laidOut(nodes: Record<string, { x: number; y: number }>, width: number, height: number): AtlasLayout {
    return { regions: [], nodes: new Map(Object.entries(nodes)), width, height, wrapped: new Map(), gaps: gapsAt(1) };
}

describe("countLineCrossings", () => {
    it("counts a line over a third card's face, and none beside it", () => {
        const through = laidOut({ lead: { x: 0, y: 0 }, blocker: { x: 0, y: 100 }, report: { x: 0, y: 200 } }, 200, 300);
        expect(countLineCrossings(lineGraph, through)).toBe(1);
        const beside = laidOut({ lead: { x: 0, y: 0 }, blocker: { x: 0, y: 100 }, report: { x: 400, y: 200 } }, 600, 300);
        expect(countLineCrossings(lineGraph, beside)).toBe(0);
    });
});

describe("pickAtlasCandidate", () => {
    const pane = { w: 1000, h: 1000 };
    const clean = laidOut({ lead: { x: 0, y: 0 }, blocker: { x: 0, y: 100 }, report: { x: 400, y: 200 } }, 900, 300);
    const crossing = laidOut({ lead: { x: 0, y: 0 }, blocker: { x: 0, y: 100 }, report: { x: 0, y: 200 } }, 900, 300);
    const inverted = laidOut({ lead: { x: 0, y: 200 }, blocker: { x: 400, y: 100 }, report: { x: 400, y: 0 } }, 900, 300);

    it("prefers the crossing-free layout at equal fit", () => {
        expect(pickAtlasCandidate([crossing, clean], pane, lineGraph)).toBe(clean);
    });

    it("prefers no report above its lead over a crossing-free inverted one", () => {
        expect(countLineCrossings(lineGraph, inverted)).toBe(0);
        expect(pickAtlasCandidate([inverted, clean], pane, lineGraph)).toBe(clean);
    });

    it("still picks the better fit over a crossing-free worse fit", () => {
        const small = laidOut({ lead: { x: 0, y: 0 }, blocker: { x: 0, y: 100 }, report: { x: 0, y: 200 } }, 200, 300);
        expect(countLineCrossings(lineGraph, small)).toBe(1);
        expect(pickAtlasCandidate([clean, small], pane, lineGraph)).toBe(small);
    });

    it("does not pass over a crossing-free readable fit for a barely larger crossing one", () => {
        const cleanClose = laidOut({ lead: { x: 0, y: 0 }, blocker: { x: 0, y: 100 }, report: { x: 400, y: 200 } }, 1400, 300);
        const crossingBigger = laidOut({ lead: { x: 0, y: 0 }, blocker: { x: 0, y: 100 }, report: { x: 0, y: 200 } }, 1250, 300);
        expect(countLineCrossings(lineGraph, cleanClose)).toBe(0);
        expect(countLineCrossings(lineGraph, crossingBigger)).toBe(1);
        expect(fitScale(crossingBigger, pane)).toBeGreaterThan(fitScale(cleanClose, pane));
        expect(pickAtlasCandidate([crossingBigger, cleanClose], pane, lineGraph)).toBe(cleanClose);
        expect(pickAtlasCandidate([cleanClose, crossingBigger], pane, lineGraph)).toBe(cleanClose);
    });
});

describe("layoutBySeatStacked", () => {
    const graph = buildAtlasGraph(
        [machine("local")],
        [
            agent("RootA", "local"),
            agent("A1", "local", "id-RootA"),
            agent("A2", "local", "id-RootA"),
            agent("RootB", "local"),
            agent("B1", "local", "id-RootB"),
            agent("Loner", "local"),
        ]
    );

    it("stacks one tree under another, loners last, every node placed once", () => {
        const laid = layoutBySeatStacked(graph, { w: 640, h: 1200 });
        expect(laid.nodes.size).toBe(6);
        const rootB = laid.nodes.get("local/RootB")!;
        const aBottom = Math.max(laid.nodes.get("local/A1")!.y, laid.nodes.get("local/A2")!.y) + NODE_H;
        expect(rootB.y).toBeGreaterThanOrEqual(aBottom);
        expect(laid.nodes.get("local/Loner")!.y).toBeGreaterThan(rootB.y);
        expect(laid.width).toBeLessThan(laid.height);
    });

    it("fits a tall pane better than the side-by-side picture", () => {
        const tall = { w: 640, h: 1200 };
        expect(fitScale(layoutBySeatStacked(graph, tall), tall)).toBeGreaterThan(fitScale(layoutBySeat(graph, tall), tall));
    });

    it("wraps a wide tree's reports, so one lead with many reports does not defeat stacking", () => {
        const wide = buildAtlasGraph(
            [machine("local")],
            [
                agent("Alpha", "local"),
                ...Array.from({ length: 9 }, (_, i) => agent(`W${i}`, "local", "id-Alpha")),
                agent("Beta", "local"),
                agent("B1", "local", "id-Beta"),
                agent("B2", "local", "id-Beta"),
                agent("Loner", "local"),
            ]
        );
        const tall = { w: 640, h: 1290 };
        const laid = layoutBySeatStacked(wide, tall);
        // Unwrapped, Alpha alone is ten cards wide (~1500px); stacked with wrapped reports the
        // picture is narrower than the tall pane and taller than it is wide, at a readable fit.
        expect(laid.width).toBeLessThan(tall.w);
        expect(laid.height).toBeGreaterThan(laid.width);
        expect(fitScale(laid, tall)).toBeGreaterThan(0.6);
        expect(fitScale(laid, tall)).toBeGreaterThan(fitScale(layoutBySeat(wide, tall), tall));
        const workerYs = new Set(Array.from({ length: 9 }, (_, i) => laid.nodes.get(`local/W${i}`)!.y));
        expect(workerYs.size).toBeGreaterThan(1);
    });

    it("fits the two-tree tall pane that cut cards at the readable floor before stacking", () => {
        // Two trees side by side (a lead with six reports; a lead with eight, one of them a
        // sub-lead with three) plus two agents with no lead: side by side the picture is wider
        // than a tall pane even at the readable floor, cutting cards on the right.
        const graph = buildAtlasGraph(
            [machine("local")],
            [
                agent("Top", "local"),
                ...Array.from({ length: 6 }, (_, i) => agent(`T${i}`, "local", "id-Top")),
                agent("Lead", "local"),
                agent("Sub", "local", "id-Lead"),
                ...Array.from({ length: 3 }, (_, i) => agent(`S${i}`, "local", "id-Sub")),
                ...Array.from({ length: 7 }, (_, i) => agent(`L${i}`, "local", "id-Lead")),
                agent("Px", "local"),
                agent("Py", "local"),
            ]
        );
        const tall = { w: 640, h: 1200 };
        const laid = layoutBySeatStacked(graph, tall);
        expect(fitScale(laid, tall)).toBeGreaterThan(0.6);
        expect(laid.width * fitScale(laid, tall)).toBeLessThanOrEqual(tall.w);
        expect(fitScale(laid, tall)).toBeGreaterThan(fitScale(layoutBySeat(graph, tall), tall));
        expect(countLineCrossings(graph, laid)).toBe(0);
    });

    it("never cuts a single wide tree off on the right in a tall pane: its reports wrap into rows", () => {
        const graph = buildAtlasGraph(
            [machine("local")],
            [agent("Solo", "local"), ...Array.from({ length: 14 }, (_, i) => agent(`R${i}`, "local", "id-Solo"))]
        );
        const tall = { w: 640, h: 1200 };
        const laid = layoutBySeatStacked(graph, tall);
        expect(laid.nodes.size).toBe(15);
        expect(fitScale(laid, tall)).toBeGreaterThan(0.6);
        expect(laid.width * fitScale(laid, tall)).toBeLessThanOrEqual(tall.w);
        expect(countLineCrossings(graph, laid)).toBe(0);
    });

    it("is empty for an empty graph", () => {
        const laid = layoutBySeatStacked(buildAtlasGraph([], []), { w: 640, h: 1200 });
        expect(laid.nodes.size).toBe(0);
        expect(laid.width).toBe(0);
    });
});

describe("heightsDigest", () => {
    it("changes when a node that is not the tallest gains or loses a line, whatever the map's order", () => {
        const before = new Map([
            ["b", 90],
            ["a", 50],
        ]) as Map<string, number>;
        const gained = new Map([
            ["a", 64],
            ["b", 90],
        ]) as Map<string, number>;
        expect(heightsDigest(before)).not.toBe(heightsDigest(gained));
        expect(heightsDigest(before)).toBe(heightsDigest(new Map([...before].reverse()) as Map<string, number>));
        expect(heightsDigest(new Map())).toBe("");
    });
});

describe("engineTileHeight", () => {
    it("is the tallest node's height, and never below the usual one", () => {
        expect(engineTileHeight(new Map())).toBe(NODE_H);
        expect(engineTileHeight(new Map([["a", 20]]))).toBe(NODE_H);
        expect(engineTileHeight(new Map([["a", 90], ["b", 50]]))).toBe(90);
    });
});
