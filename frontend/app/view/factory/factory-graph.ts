// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory graph's model (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §3, §5.2): srv's
// stage graph as data, laid over one board's own stage set and live counts. A board stage that takes
// several sources is one node summing them; a source no stage takes draws no node. Pure, with its tests.

import { columnsFor, ENGINE_PAD, wrapWidthForColumns, type LayoutGraphInput, type LayoutPoint } from "../drone/drone-layout";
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


/** The fixed tile every drawn stage and gate occupies; the buttons inside it fill it. */
export const FACTORY_TILE = { width: 176, height: 56 };

/** One tile of the drawn flow: a stage node, or a gate after its node. */
export interface FactoryFlowItem {
    kind: "node" | "gate";
    /** The model id (a stage's or gate's own, for lookup and selection). */
    id: string;
    /**
     * The layout key: kind-qualified, because a stage and a gate can share one id
     * (the built-in graph has both a `review` stage and a `review` gate) — as raw
     * layout keys they would share one position and one worker node.
     */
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

/** The flow's edges: each tile to the next, which is the chain's own order with gates riding along it. */
export function factoryFlowEdges(items: readonly FactoryFlowItem[]): LayoutGraphInput["edges"] {
    return items.slice(1).map((item, i) => ({ id: `${items[i].key}>${item.key}`, source: items[i].key, target: item.key }));
}

/**
 * The wrap width to ask the engine for at a given container width. The drawn
 * stage is wider than its tiles: measured against the engine, the drawing
 * including the row-turn gutter bends (which run 58 px past the last tile's
 * right edge and 46 px left of the first tile's margin) spans
 * cols * (tile + gap) + 80 — so the column count is chosen for the container
 * minus the canvas padding (8 px a side) and that 80 px, not for the tiles
 * alone. Asking at the plain container width chose one column too many in a
 * band of widths (750 px asked for three columns needing 752 px), which left
 * the graph side-scrolling where a wrap would have fitted.
 */
export function factoryWrapWidth(containerWidth: number): number {
    const cols = Math.max(1, Math.floor((containerWidth - 16 - 80) / (FACTORY_TILE.width + 48)));
    return wrapWidthForColumns(cols, FACTORY_TILE.width);
}

/**
 * How far the drawn stage must scale down to fit the container, below 1 only
 * when even the one-column stage (304 px with its gutter bends) is wider than
 * the space the canvas padding leaves — a pane sliver under about 320 px. The
 * tiles shrink rather than side-scroll: at that width the alternative cuts
 * every label at the pane edge, and the drawing staying whole matters more
 * than tile size (the pane, not the user, chose the size). 1 at ordinary widths.
 */
export function factoryFitScale(containerWidth: number, stageWidth: number): number {
    if (containerWidth <= 0 || stageWidth <= 0) return 1;
    return Math.min(1, (containerWidth - 16) / stageWidth);
}

/**
 * Where the tiles sit before the layout worker answers (and if it never does):
 * the intended columns at the engine's own gaps and margin, reading left to
 * right like words — the same shape the engine returns, so the swap to its
 * positions and bends is a refinement, not a jump to a different drawing.
 */
export function factoryFallbackLayout(
    items: readonly FactoryFlowItem[],
    wrapWidth: number,
): { positions: Record<string, LayoutPoint>; width: number; height: number } {
    if (items.length === 0) return { positions: {}, width: 0, height: 0 };
    const cols = Math.min(columnsFor(wrapWidth, FACTORY_TILE.width), items.length);
    const rows = Math.ceil(items.length / cols);
    const positions: Record<string, LayoutPoint> = {};
    items.forEach((item, i) => {
        positions[item.key] = {
            x: ENGINE_PAD + (i % cols) * (FACTORY_TILE.width + 48),
            y: ENGINE_PAD + Math.floor(i / cols) * (FACTORY_TILE.height + 24),
        };
    });
    return {
        positions,
        width: 2 * ENGINE_PAD + cols * FACTORY_TILE.width + (cols - 1) * 48,
        height: 2 * ENGINE_PAD + rows * FACTORY_TILE.height + (rows - 1) * 24,
    };
}
