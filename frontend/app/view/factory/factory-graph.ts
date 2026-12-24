// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory graph's model (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §3, §5.2): srv's
// stage graph as data, laid over one board's own stage set and live counts. A board stage that takes
// several sources is one node summing them; a source no stage takes draws no node. Pure, with its tests.

import type { KanbanStage } from "../kanban/kanban-stages";
import type { KanbanFactoryGraph } from "../kanban/kanban-types";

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
        { id: "look-check", after: "merged", tracked: false, who: "agent", resets_on: "new_head", needs: "marks" },
        { id: "operator-word", after: "merged", tracked: false, who: "person", resets_on: "none", needs: "marks" },
    ],
};

/** One drawn node: a board stage, with the sources it sums. */
export interface FactoryNode {
    /** The first source's graph id (the node's stable key). */
    id: string;
    sources: string[];
    stage: KanbanStage;
    /** The Drone that automates this stage, when the graph definition names one; otherwise null. */
    drone: string | null;
}

/** One drawn gate, attached after a node. */
export interface FactoryGate {
    id: string;
    afterNodeId: string;
    /** The graph's own name for the gate, for one the app has no words for. */
    label: string | null;
    /** A stored factory's own who/needs/resets_on words, empty on the built-in (translated) gates. */
    who: string;
    needs: string;
    resetsOn: string;
}

export interface FactoryModel {
    nodes: FactoryNode[];
    gates: FactoryGate[];
}

/** A plan's own gate, as `factory.template` and `factory.export` give it. */
export type FactoryPlanGate = Omit<KanbanFactoryGraph["gates"][number], "tracked">;

/** The graph a plan draws: the built-in stages and edges with the plan's gates. */
export function factoryPlanGraph(gates: readonly FactoryPlanGate[]): KanbanFactoryGraph {
    return { ...DEFAULT_FACTORY_GRAPH, gates: gates.map((g) => ({ ...g, tracked: false })) };
}

/** The nodes a board draws from `graph`: one per board stage that takes a graphed source, in graph order. */
export function factoryNodes(graph: KanbanFactoryGraph, stages: readonly KanbanStage[]): FactoryNode[] {
    const groups = new Map<string, FactoryNode>();
    for (const node of graph.nodes) {
        const stage = stages.find((s) => s.takes.includes(node.stage as KanbanStage["takes"][number]));
        if (!stage) continue;
        const group = groups.get(stage.id) ?? { id: node.id, sources: [], stage, drone: node.drone ?? null };
        group.sources.push(node.stage);
        groups.set(stage.id, group);
    }
    return [...groups.values()];
}

/** The gates `graph` draws over `nodes`, each after its node's group (after the next drawn node when its own is not drawn). */
export function factoryGates(graph: KanbanFactoryGraph, nodes: readonly FactoryNode[]): FactoryGate[] {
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
            label: gate.label ?? null,
            who: gate.who ?? "",
            needs: gate.needs ?? "",
            resetsOn: gate.resets_on ?? "",
        });
    }
    return out;
}

/** The full model for one board. */
export function factoryModel(graph: KanbanFactoryGraph, stages: readonly KanbanStage[]): FactoryModel {
    const nodes = factoryNodes(graph, stages);
    return { nodes, gates: factoryGates(graph, nodes) };
}

/** One step of the drawn flow: a stage node, or a gate after its node. */
export interface FactoryFlowItem {
    kind: "node" | "gate";
    /** The model id (a stage's or gate's own, for lookup and selection). */
    id: string;
    /** Kind-qualified, because a stage and a gate can share one id (the built-in graph has both a `review` of each). */
    key: string;
}

/** The flow sequence: each chain node followed by its gates, in model order. */
export function factoryFlowItems(chain: readonly FactoryNode[], gates: readonly FactoryGate[]): FactoryFlowItem[] {
    const items: FactoryFlowItem[] = [];
    for (const node of chain) {
        items.push({ kind: "node", id: node.id, key: `node:${node.id}` });
        for (const gate of gates) {
            if (gate.afterNodeId === node.id) items.push({ kind: "gate", id: gate.id, key: `gate:${gate.id}` });
        }
    }
    return items;
}
