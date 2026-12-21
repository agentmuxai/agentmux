// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory graph's model (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §3, §5.2): srv's
// stage graph as data, laid over one board's own stage set and live counts. A board stage that takes
// several sources is one node summing them; a source no stage takes draws no node. Pure, with its tests.

import { columnsFor, ENGINE_PAD, wrapWidthForColumns, type LayoutGraphInput, type LayoutPoint } from "../drone/drone-layout";
import type { KanbanStage } from "../kanban/kanban-stages";
import type { KanbanFactoryGraph, KanbanGateMark, KanbanStageCounts } from "../kanban/kanban-types";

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
    /** Counted by the app, or marked by agents (a gate that needs marks is tracked once it has one). */
    tracked: boolean;
    /** How many wait at it, or null for a rule-only gate. */
    count: number | null;
    /** Whether agents' marks make it tracked (not the app's own computation). */
    marked: boolean;
    /** Of `count`, the tasks whose mark says the gate failed. */
    failing: number;
    /** The newest marks, newest first (a marked gate only). */
    recent: KanbanGateMark[];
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
    const live = new Map((counts?.gates ?? []).map((g) => [g.id, g]));
    const nodeOf = (source: string) => nodes.find((n) => n.sources.includes(source));
    const out: FactoryGate[] = [];
    for (const gate of graph.gates) {
        let node = nodeOf(gate.after);
        if (!node) {
            const at = graph.nodes.findIndex((n) => n.stage === gate.after);
            node = nodes.find((n) => graph.nodes.findIndex((g) => g.stage === n.sources[0]) > at);
        }
        if (!node) continue;
        const entry = live.get(gate.id);
        const marked = entry?.source === "marked";
        const tracked = gate.tracked || marked;
        out.push({
            id: gate.id,
            afterNodeId: node.id,
            tracked,
            count: tracked ? (entry?.count ?? 0) : null,
            marked,
            failing: marked ? (entry?.failing ?? 0) : 0,
            recent: marked ? (entry?.recent ?? []) : [],
            label: gate.label ?? null,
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

// ── The drawn flow ────────────────────────────────────────────────────
// The graph the pane draws: the main chain's nodes in graph order with each
// node's gates as tiles right after it, laid out by the shared wrapping
// engine (../drone/drone-layout.ts, the Drone canvas's module) — rows when
// the pane is wide, one column when narrow, with no separate code path per
// shape (the layout report §9). A gate whose node is not in the chain (the
// lone Needs stage, drawn apart) draws no tile, as before.

/** The fixed tile every drawn stage and gate occupies; the buttons inside it fill it. */
export const FACTORY_TILE = { width: 176, height: 88 };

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
