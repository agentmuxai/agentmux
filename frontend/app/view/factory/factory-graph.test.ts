// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory graph model over a board's stage set (factory-graph.ts): the default board draws one
// node per source; a custom stage grouping sources is one node summing them; gates attach after
// their node, or after the next drawn node when their own stage is absent.

import { describe, expect, it } from "vitest";

import { DEFAULT_FACTORY_GRAPH, factoryModel } from "./factory-graph";
import { defaultStages, type KanbanStage } from "../kanban/kanban-stages";
import type { KanbanStageCounts } from "../kanban/kanban-types";

const NOW = 10_000_000;

function counts(stages: KanbanStageCounts["stages"], gates: KanbanStageCounts["gates"] = []): KanbanStageCounts {
    return { board: "main", now: NOW, stages, gates, graph: DEFAULT_FACTORY_GRAPH };
}

function stage(id: string, name: string, takes: KanbanStage["takes"]): KanbanStage {
    return { id, name, colour: "muted", takes } as KanbanStage;
}

describe("factoryModel", () => {
    it("draws the default board one node per source with its counts", () => {
        const model = factoryModel(
            DEFAULT_FACTORY_GRAPH,
            counts([
                { stage: "backlog", count: 6, held: 1, oldest_updated_at: NOW - 3_600_000, median_tokens: 100 },
                { stage: "review", count: 2, held: 0, oldest_updated_at: NOW - 60_000, median_tokens: 50 },
            ]),
            defaultStages()
        );
        expect(model.nodes.map((n) => n.id)).toEqual(["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"]);
        const backlog = model.nodes[0];
        expect(backlog.count).toBe(6);
        expect(backlog.held).toBe(1);
        expect(backlog.medianTokens).toBe(100);
        expect(model.nodes[5].oldestUpdatedAt).toBe(NOW - 60_000);
    });

    it("sums a custom stage's sources into one node", () => {
        const stages = [stage("st-a", "Waiting", ["backlog", "specd"]), stage("st-b", "Shipped", ["merged", "released"])];
        const model = factoryModel(
            DEFAULT_FACTORY_GRAPH,
            counts([
                { stage: "backlog", count: 2, held: 1, oldest_updated_at: NOW - 7_200_000, median_tokens: 10 },
                { stage: "specd", count: 3, held: 0, oldest_updated_at: NOW - 3_600_000, median_tokens: 30 },
                { stage: "merged", count: 4, held: 0, oldest_updated_at: null, median_tokens: null },
                { stage: "released", count: 6, held: 0, oldest_updated_at: null, median_tokens: null },
            ]),
            stages
        );
        expect(model.nodes.map((n) => n.stage.id)).toEqual(["st-a", "st-b"]);
        const waiting = model.nodes[0];
        expect(waiting.count).toBe(5);
        expect(waiting.held).toBe(1);
        expect(waiting.oldestUpdatedAt).toBe(NOW - 7_200_000);
        // Weighted median of 10 (x2) and 30 (x3) is 30.
        expect(waiting.medianTokens).toBe(30);
        expect(model.nodes[1].count).toBe(10);
    });

    it("attaches gates after their node and counts the tracked ones", () => {
        const model = factoryModel(
            DEFAULT_FACTORY_GRAPH,
            counts([], [
                { id: "spec-approval", count: 1 },
                { id: "checks", count: 2 },
                { id: "review", count: 3 },
                { id: "merge-queue", count: 1 },
            ]),
            defaultStages()
        );
        const gate = (id: string) => model.gates.find((g) => g.id === id);
        expect(gate("spec-approval")).toMatchObject({ afterNodeId: "specd", tracked: true, count: 1 });
        expect(gate("checks")).toMatchObject({ afterNodeId: "progress", count: 2 });
        expect(gate("merge-queue")).toMatchObject({ afterNodeId: "review", count: 1 });
        // Rule-only gates carry no count.
        expect(gate("look-check")).toMatchObject({ afterNodeId: "merged", tracked: false, count: null });
        expect(gate("operator-word")?.count).toBeNull();
    });

    it("carries the drone that automates a stage from the graph definition, where one is named", () => {
        const graph = {
            ...DEFAULT_FACTORY_GRAPH,
            nodes: DEFAULT_FACTORY_GRAPH.nodes.map((n) => (n.stage === "progress" ? { ...n, drone: "drone-triager" } : n)),
        };
        const model = factoryModel(graph, counts([]), defaultStages());
        expect(model.nodes.find((n) => n.id === "progress")?.drone).toBe("drone-triager");
        expect(model.nodes.find((n) => n.id === "backlog")?.drone).toBeNull();
    });

    it("moves a gate to the next drawn node when its stage is not on the board", () => {
        const stages = defaultStages().filter((s) => s.id !== "specd");
        const model = factoryModel(DEFAULT_FACTORY_GRAPH, counts([]), stages);
        expect(model.nodes.some((n) => n.id === "specd")).toBe(false);
        expect(model.gates.find((g) => g.id === "spec-approval")?.afterNodeId).toBe("progress");
    });
});
