// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory graph's model (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §3, §5.2): srv's
// stage graph as data, laid over one board's own stage set and live counts. A board stage that takes
// several sources is one node summing them; a source no stage takes draws no node. Pure, with its tests.

import type { KanbanStage } from "../kanban/kanban-stages";
import type { KanbanFactoryGraph, KanbanStageCounts } from "../kanban/kanban-types";

/** The built-in graph, for an older srv that sends none: the same definition srv ships (§3). */
export const DEFAULT_FACTORY_GRAPH: KanbanFactoryGraph = {
    nodes: ["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"].map((stage) => ({ id: stage, stage })),
    edges: [
        { from: "backlog", to: "research", kind: "flow" },
        { from: "research", to: "specd", kind: "flow" },
        { from: "specd", to: "progress", kind: "spec-to-build" },
        { from: "progress", to: "review", kind: "flow" },
        { from: "review", to: "merged", kind: "flow" },
        { from: "merged", to: "released", kind: "flow" },
    ],
    gates: [
        { id: "spec-approval", after: "specd", tracked: true },
        { id: "checks", after: "progress", tracked: true },
        { id: "review", after: "progress", tracked: true },
        { id: "merge-queue", after: "review", tracked: true },
        { id: "look-check", after: "merged", tracked: false },
        { id: "operator-word", after: "merged", tracked: false },
    ],
};

/** One drawn node: a board stage, with the sources it sums. */
export interface FactoryNode {
    /** The first source's graph id (the node's stable key). */
    id: string;
    sources: string[];
    stage: KanbanStage;
    count: number;
    held: number;
    oldestUpdatedAt: number | null;
    medianTokens: number | null;
    /** The Drone that automates this stage, when the graph definition names one; otherwise null. */
    drone: string | null;
}

/** One drawn gate, attached after a node. */
export interface FactoryGate {
    id: string;
    afterNodeId: string;
    tracked: boolean;
    /** How many wait at it, or null for a rule-only gate. */
    count: number | null;
    /** The gate's own words from a stored factory's graph, empty on the built-in (translated) gates. */
    label: string;
    who: string;
    needs: string;
    resetsOn: string;
}

export interface FactoryModel {
    nodes: FactoryNode[];
    gates: FactoryGate[];
}

/** The count-weighted median of per-source medians (each source contributes its median `count` times). */
function weightedMedian(pairs: Array<{ median: number; count: number }>): number | null {
    const live = pairs.filter((p) => p.count > 0).sort((a, b) => a.median - b.median);
    const total = live.reduce((n, p) => n + p.count, 0);
    if (total === 0) return null;
    let seen = 0;
    for (const p of live) {
        seen += p.count;
        if (seen * 2 >= total) return p.median;
    }
    return live[live.length - 1].median;
}

/** The nodes a board draws from `graph`: one per board stage that takes a graphed source, in graph order. */
export function factoryNodes(graph: KanbanFactoryGraph, counts: KanbanStageCounts | null, stages: readonly KanbanStage[]): FactoryNode[] {
    const bySource = new Map((counts?.stages ?? []).map((s) => [s.stage, s]));
    const groups = new Map<string, { id: string; sources: string[]; stage: KanbanStage; drone: string | null }>();
    for (const node of graph.nodes) {
        const stage = stages.find((s) => s.takes.includes(node.stage as KanbanStage["takes"][number]));
        if (!stage) continue;
        const group = groups.get(stage.id) ?? { id: node.id, sources: [], stage, drone: node.drone ?? null };
        group.sources.push(node.stage);
        groups.set(stage.id, group);
    }
    return [...groups.values()].map((group) => {
        let oldest: number | null = null;
        const medians: Array<{ median: number; count: number }> = [];
        let count = 0;
        let held = 0;
        for (const source of group.sources) {
            const c = bySource.get(source);
            if (!c) continue;
            count += c.count;
            held += c.held;
            if (c.oldest_updated_at !== null) oldest = oldest === null ? c.oldest_updated_at : Math.min(oldest, c.oldest_updated_at);
            if (c.median_tokens !== null) medians.push({ median: c.median_tokens, count: c.count });
        }
        return { id: group.id, sources: group.sources, stage: group.stage, count, held, oldestUpdatedAt: oldest, medianTokens: weightedMedian(medians), drone: group.drone };
    });
}

/** The gates `graph` draws over `nodes`, each after its node's group (after the next drawn node when its own is not drawn). */
export function factoryGates(graph: KanbanFactoryGraph, counts: KanbanStageCounts | null, nodes: readonly FactoryNode[]): FactoryGate[] {
    const waiting = new Map((counts?.gates ?? []).map((g) => [g.id, g.count]));
    const nodeOf = (source: string) => nodes.find((n) => n.sources.includes(source));
    const out: FactoryGate[] = [];
    for (const gate of graph.gates) {
        let node = nodeOf(gate.after);
        if (!node) {
            const at = graph.nodes.findIndex((n) => n.stage === gate.after);
            node = nodes.find((n) => graph.nodes.findIndex((g) => g.stage === n.sources[0]) > at);
        }
        if (!node) continue;
        out.push({
            id: gate.id,
            afterNodeId: node.id,
            tracked: gate.tracked,
            count: gate.tracked ? (waiting.get(gate.id) ?? 0) : null,
            label: gate.label ?? "",
            who: gate.who ?? "",
            needs: gate.needs ?? "",
            resetsOn: gate.resets_on ?? "",
        });
    }
    return out;
}

/** The full model for one board. */
export function factoryModel(graph: KanbanFactoryGraph, counts: KanbanStageCounts | null, stages: readonly KanbanStage[]): FactoryModel {
    const nodes = factoryNodes(graph, counts, stages);
    return { nodes, gates: factoryGates(graph, counts, nodes) };
}
