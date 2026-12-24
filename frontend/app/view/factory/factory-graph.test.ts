// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory graph model over a board's stage set (factory-graph.ts): the default board draws one
// node per source; a custom stage grouping sources is one node; gates attach after their node, or
// after the next drawn node when their own stage is absent. The model carries nothing about tasks.

import { describe, expect, it } from "vitest";

import {
    DEFAULT_FACTORY_GRAPH,
    FACTORY_TILE,
    factoryFallbackLayout,
    factoryFitScale,
    factoryFlowEdges,
    factoryFlowItems,
    factoryModel,
    factoryPlanGraph,
    factoryWrapWidth,
    type FactoryGate,
    type FactoryNode,
} from "./factory-graph";
import { defaultStages, type KanbanStage } from "../kanban/kanban-stages";

function stage(id: string, name: string, takes: KanbanStage["takes"]): KanbanStage {
    return { id, name, colour: "muted", takes } as KanbanStage;
}

describe("factoryModel", () => {
    it("draws the default board one node per source", () => {
        const model = factoryModel(DEFAULT_FACTORY_GRAPH, defaultStages());
        expect(model.nodes.map((n) => n.id)).toEqual(["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"]);
    });

    it("draws a custom stage as one node holding its sources", () => {
        const stages = [stage("st-a", "Waiting", ["backlog", "specd"]), stage("st-b", "Shipped", ["merged", "released"])];
        const model = factoryModel(DEFAULT_FACTORY_GRAPH, stages);
        expect(model.nodes.map((n) => n.stage.id)).toEqual(["st-a", "st-b"]);
        expect(model.nodes[0].sources).toEqual(["backlog", "specd"]);
    });

    it("attaches gates after their node", () => {
        const model = factoryModel(DEFAULT_FACTORY_GRAPH, defaultStages());
        const after = (id: string) => model.gates.find((g) => g.id === id)?.afterNodeId;
        expect(after("spec-approval")).toBe("specd");
        expect(after("checks")).toBe("progress");
        expect(after("merge-queue")).toBe("review");
        expect(after("look-check")).toBe("merged");
    });

    it("draws a plan's own gates in place of the built-in ones", () => {
        const graph = factoryPlanGraph([{ id: "sources-checked", after: "review", label: "Sources checked" }]);
        const model = factoryModel(graph, defaultStages());
        expect(model.gates.map((g) => g.id)).toEqual(["sources-checked"]);
        expect(model.nodes).toHaveLength(8);
    });

    it("carries a gate's own label from the graph, for one the app has no words for", () => {
        const graph = {
            ...DEFAULT_FACTORY_GRAPH,
            gates: [...DEFAULT_FACTORY_GRAPH.gates, { id: "sources-checked", after: "review", tracked: false, label: "Sources checked", who: "agent" as const, needs: "marks" as const }],
        };
        const model = factoryModel(graph, defaultStages());
        expect(model.gates.find((g) => g.id === "sources-checked")?.label).toBe("Sources checked");
        expect(model.gates.find((g) => g.id === "checks")?.label).toBeNull();
    });

    it("carries the drone that automates a stage from the graph definition, where one is named", () => {
        const graph = {
            ...DEFAULT_FACTORY_GRAPH,
            nodes: DEFAULT_FACTORY_GRAPH.nodes.map((n) => (n.stage === "progress" ? { ...n, drone: "drone-triager" } : n)),
        };
        const model = factoryModel(graph, defaultStages());
        expect(model.nodes.find((n) => n.id === "progress")?.drone).toBe("drone-triager");
        expect(model.nodes.find((n) => n.id === "backlog")?.drone).toBeNull();
    });

    it("interleaves gates after their node in the drawn flow, dropping gates of undrawn nodes", () => {
        const node = (id: string) => ({ id }) as FactoryNode;
        const gate = (id: string, afterNodeId: string) => ({ id, afterNodeId }) as FactoryGate;
        const items = factoryFlowItems(
            [node("a"), node("b")],
            [gate("g1", "a"), gate("g2", "a"), gate("g3", "needs"), gate("g4", "b")],
        );
        expect(items).toEqual([
            { kind: "node", id: "a", key: "node:a" },
            { kind: "gate", id: "g1", key: "gate:g1" },
            { kind: "gate", id: "g2", key: "gate:g2" },
            { kind: "node", id: "b", key: "node:b" },
            { kind: "gate", id: "g4", key: "gate:g4" },
        ]);
        expect(factoryFlowEdges(items)).toEqual([
            { id: "node:a>gate:g1", source: "node:a", target: "gate:g1" },
            { id: "gate:g1>gate:g2", source: "gate:g1", target: "gate:g2" },
            { id: "gate:g2>node:b", source: "gate:g2", target: "node:b" },
            { id: "node:b>gate:g4", source: "node:b", target: "gate:g4" },
        ]);
    });

    it("keeps a stage and gate sharing one id apart as layout keys (the built-in review pair)", () => {
        const node = (id: string) => ({ id }) as FactoryNode;
        const gate = (id: string, afterNodeId: string) => ({ id, afterNodeId }) as FactoryGate;
        const items = factoryFlowItems([node("progress"), node("review")], [gate("review", "progress")]);
        expect(items.map((i) => i.key)).toEqual(["node:progress", "gate:review", "node:review"]);
        const edges = factoryFlowEdges(items);
        expect(edges.every((e) => e.source !== e.target)).toBe(true);
        const laid = factoryFallbackLayout(items, 800);
        expect(new Set(Object.values(laid.positions).map((p) => `${p.x},${p.y}`)).size).toBe(3);
    });

    it("lays the fallback out in reading order at the given width, one column when narrow", () => {
        const items = [
            { kind: "node" as const, id: "a", key: "node:a" },
            { kind: "gate" as const, id: "g", key: "gate:g" },
            { kind: "node" as const, id: "b", key: "node:b" },
            { kind: "node" as const, id: "c", key: "node:c" },
        ];
        const wide = factoryFallbackLayout(items, 800);
        expect(wide.positions).toEqual({
            "node:a": { x: 12, y: 12 },
            "gate:g": { x: 12 + FACTORY_TILE.width + 48, y: 12 },
            "node:b": { x: 12 + 2 * (FACTORY_TILE.width + 48), y: 12 },
            "node:c": { x: 12, y: 12 + FACTORY_TILE.height + 24 },
        });
        expect(wide.height).toBe(24 + 2 * FACTORY_TILE.height + 24);
        const narrow = factoryFallbackLayout(items, FACTORY_TILE.width);
        expect(narrow.positions["node:b"]).toEqual({ x: 12, y: 12 + 2 * (FACTORY_TILE.height + 24) });
        expect(factoryFallbackLayout([], 800)).toEqual({ positions: {}, width: 0, height: 0 });
    });

    it("asks the engine for a wrap width whose drawing (gutter bends included) fits the container", () => {
        // The drawn stage spans cols * 224 + 80 (measured); the container gives up
        // 16 px of canvas padding. 750 px therefore asks for two columns (three
        // would need 752 px of stage in 734 px of canvas and side-scroll), and
        // three columns start exactly where they fit.
        expect(factoryWrapWidth(750)).toBe(424);
        expect(factoryWrapWidth(767)).toBe(424);
        expect(factoryWrapWidth(768)).toBe(648);
        expect(factoryWrapWidth(1000)).toBe(872);
        expect(factoryWrapWidth(168)).toBe(200);
    });

    it("scales the stage down only when even one column is wider than the pane sliver left", () => {
        // The one-column stage with gutter bends is 304 px: at 320 px of graph it
        // fits whole, at 168 px it would side-scroll and cut the labels, so the
        // drawing scales to the space the canvas padding leaves instead.
        expect(factoryFitScale(320, 304)).toBe(1);
        expect(factoryFitScale(1000, 752)).toBe(1);
        expect(factoryFitScale(168, 304)).toBeCloseTo(152 / 304);
        expect(factoryFitScale(0, 304)).toBe(1);
        expect(factoryFitScale(168, 0)).toBe(1);
    });

    it("moves a gate to the next drawn node when its stage is not on the board", () => {
        const stages = defaultStages().filter((s) => s.id !== "specd");
        const model = factoryModel(DEFAULT_FACTORY_GRAPH, stages);
        expect(model.nodes.some((n) => n.id === "specd")).toBe(false);
        expect(model.gates.find((g) => g.id === "spec-approval")?.afterNodeId).toBe("progress");
    });
});
