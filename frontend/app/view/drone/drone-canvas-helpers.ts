// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The canvas's pure helpers, split out of drone-view.tsx along its seams: the port and
// edge geometry (the single source of truth for where a wire attaches, so rendered
// ports and edge paths always line up) and the "Copy …" menu entries for nodes and
// run rows. Nothing here measures a node: the fixed tile size is the layout footprint,
// and a selected node's editor is an overlay beside the tile, so wires never move
// when a node is selected.

import { t } from "@/app/i18n/i18n";
import type { CopyMenuEntry } from "@/app/store/contextmenu";
import { blockMeta } from "./block-registry";
import { splitLoopEdges, type LayoutPoint } from "./drone-layout";
import { displayedPosition, type DroneViewModel } from "./drone-model";
import type { BlockKind, FlowEdge, FlowNode } from "./drone-types";

/**
 * "Copy …" entries for a node's right-click menu. `.drone-node` is
 * `user-select: none` and the collapsed summary is `truncate`d, so the full
 * task / URL / expression / template is otherwise uncopyable until the node is
 * selected and its editor inputs open. The inputs carry their own text menu
 * (`showTextInputContextMenu` stops propagation), so this only fires on the
 * header, summary, and padding. The header label is just the kind name
 * ("Agent", "API"), so nothing there is worth copying.
 */
export function nodeCopyEntries(n: FlowNode): CopyMenuEntry[] {
    const str = (key: string): string => {
        const v = n.data[key];
        return typeof v === "string" ? v : "";
    };
    const entries: CopyMenuEntry[] = [];
    switch (n.data.kind) {
        case "agent":
            entries.push({ label: t("drone.copy.task"), value: str("task") });
            break;
        case "message":
            entries.push({ label: t("drone.copy.message"), value: str("body") });
            break;
        case "task":
            entries.push({ label: t("drone.copy.title"), value: str("title") }, { label: t("drone.copy.taskText"), value: str("body") });
            break;
        case "notify":
            entries.push({ label: t("drone.copy.title"), value: str("title") }, { label: t("drone.copy.text"), value: str("body") });
            break;
        case "mark_gate":
            entries.push({ label: t("drone.field.gate"), value: str("gate") }, { label: t("drone.field.evidenceHash"), value: str("hash") });
            break;
        case "app_query":
            entries.push({ label: t("drone.copy.query"), value: str("query") });
            break;
        case "spawn":
            entries.push({ label: t("drone.copy.brief"), value: str("brief") });
            break;
        case "api":
            entries.push({ label: t("drone.copy.url"), value: str("url") }, { label: t("drone.copy.requestBody"), value: str("body") });
            break;
        case "condition":
            entries.push({ label: t("drone.copy.expression"), value: str("expr") });
            break;
        case "response":
            entries.push({ label: t("drone.copy.template"), value: str("template") });
            break;
        case "variables": {
            const vars = (n.data["entries"] as Array<{ name: string; value: string }> | undefined) ?? [];
            entries.push({ label: t("drone.copy.variables"), value: vars.map((v) => `${v.name}=${v.value}`).join("\n") });
            break;
        }
    }
    entries.push({ label: t("drone.copy.nodeId"), value: n.id });
    return entries;
}

/** "Copy …" entries for a run-panel row: the id is displayed truncated to 8 chars. */
export function runCopyEntries(r: { id: string; output: string; error?: string | null }): CopyMenuEntry[] {
    return [
        { label: t("drone.copy.runId"), value: r.id },
        { label: t("drone.copy.error"), value: r.error },
        { label: t("drone.copy.output"), value: r.output },
    ];
}

// ── Port + edge geometry ──────────────────────────────────────────────
// Every node is the same fixed tile (TILE_W wide, `.drone-node`); ports sit on the left
// (inputs) and right (outputs) edges, distributed vertically around the header.

// The one tile width, in flow pixels; `.drone-node`'s CSS width is this same value.
export const TILE_W = 144;

/** The tile height layout assumes (a node's resting height; its editor is an overlay, never part of the tile). */
export const TILE_H = 76;

/** The position a node is drawn at in the current layout mode: derived in Auto, stored in Manual; mid-glide, the animated one. */
export function displayPos(m: DroneViewModel, n: FlowNode): { x: number; y: number } {
    if (m.layoutModeAtom() === "auto") {
        const animated = m.animatedPositionsAtom()?.[n.id];
        if (animated) return animated;
    }
    return displayedPosition(m.layoutModeAtom(), m.derivedPositionsAtom(), n);
}

/** Vertical offset (px, node-relative) of port `idx` of `count`. */
export function portOffsetY(count: number, idx: number): number {
    return 26 + (idx - (count - 1) / 2) * 20;
}

/** Flow-space center of a node's port, at the position it is drawn at (`at`: derived in Auto, stored in Manual). */
export function portFlowPos(
    node: FlowNode,
    side: "in" | "out",
    handleId: string,
    at: { x: number; y: number } = node.position,
): { x: number; y: number } {
    const meta = blockMeta(node.data.kind as BlockKind);
    const list = side === "out" ? meta.outputs : meta.inputs;
    const idx = Math.max(0, list.findIndex((h) => h.id === handleId));
    return {
        x: side === "out" ? at.x + TILE_W : at.x,
        y: at.y + portOffsetY(list.length, idx),
    };
}

/** Horizontal cubic bezier between two points (left→right flow). */
export function bezierPath(x1: number, y1: number, x2: number, y2: number): string {
    const dx = Math.max(40, Math.abs(x2 - x1) * 0.5);
    return `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`;
}

// ── Drawn edge geometry ───────────────────────────────────────────────
// What shape an edge takes on the canvas: the layout engine's bend points when a
// settled Auto layout gave them (a row-turn edge runs in the gutter between rows,
// full-width, instead of cutting back across the tiles above it), a channel arc for
// a loop (back) edge in either mode, and the port-to-port bezier everywhere else
// (Manual positions have no bends, and mid-glide the tiles are moving, so the wire
// stays attached to their ports and takes the bends when the glide settles).

/** How far a loop edge's channel sits below the whole drawing. */
const LOOP_INSET = 28;
/** Extra channel depth per additional loop edge, so parallel loop arcs do not share one channel. */
const LOOP_LANE_STEP = 16;
/**
 * How far a loop arc's risers step out per lane, capped inside the 48 px gap between tile columns.
 * At 4 px a lane, lanes 0–4 land on distinct risers and the cap is reached at lane 4; lanes beyond
 * that share lane 4's riser x (their channels still sit deeper, so the arcs stay apart).
 */
const LOOP_RISER_STEP = 4;
const LOOP_RISER_CAP = 44;

/** The y of a loop edge's channel: below every tile, one lane deeper per additional loop edge. */
export function loopChannelY(drawingBottomY: number, lane: number): number {
    return drawingBottomY + LOOP_INSET + lane * LOOP_LANE_STEP;
}

/**
 * The lowest tile bottom over a drawing's drawn positions — the `drawingBottomY` loop channels run
 * below. Shared by the edge render and by Fit's drawn box so the two can never disagree: each takes
 * the true maximum, even when every tile sits above y = 0 (Manual positions can), and 0 only when
 * the drawing has no tiles at all.
 */
export function lowestTileBottom(positions: readonly LayoutPoint[], tileHeight: number): number {
    if (positions.length === 0) return 0;
    return positions.reduce((b, p) => Math.max(b, p.y + tileHeight), -Infinity);
}

/** The loop (back) edges of a graph and their lane — the index among loop edges, in model order. */
export function loopEdgeLanes(graph: { nodes: FlowNode[]; edges: Array<{ id: string; source: string; target: string }> }): Map<string, number> {
    const { loopEdgeIds } = splitLoopEdges(graph.nodes, graph.edges);
    return new Map(loopEdgeIds.map((id, i) => [id, i] as const));
}

function dedupePoints(points: LayoutPoint[]): LayoutPoint[] {
    return points.filter((p, i) => i === 0 || p.x !== points[i - 1].x || p.y !== points[i - 1].y);
}

/**
 * A loop edge's arc: out of the source's port, down in the gap column right of the
 * source tile, along a channel below the whole drawing, up in the gap column left
 * of the target tile, and into its port. Routing under every tile (not just under
 * the edge's own two) is what keeps the channel and risers in the gutters at any
 * lane: a per-lane channel under the lower tile would step into the next row, and
 * risers past the column gap would step into the neighbouring column. A self-loop
 * takes the same channel under the drawing (its own tile included).
 */
function loopArcPoints(a: LayoutPoint, b: LayoutPoint, channelY: number, lane: number): LayoutPoint[] {
    const riserInset = Math.min(LOOP_INSET + lane * LOOP_RISER_STEP, LOOP_RISER_CAP);
    return dedupePoints([
        a,
        { x: a.x + riserInset, y: a.y },
        { x: a.x + riserInset, y: channelY },
        { x: b.x - riserInset, y: channelY },
        { x: b.x - riserInset, y: b.y },
        b,
    ]);
}

/** The points an edge is drawn through, or null when it takes the port-to-port bezier instead. */
export function edgeDrawPoints(
    edge: FlowEdge,
    src: FlowNode,
    dst: FlowNode,
    srcPos: LayoutPoint,
    dstPos: LayoutPoint,
    opts: { bends?: LayoutPoint[] | null; lane?: number; drawingBottomY?: number },
): LayoutPoint[] | null {
    const a = portFlowPos(src, "out", edge.sourceHandle ?? "out", srcPos);
    const b = portFlowPos(dst, "in", edge.targetHandle ?? "in", dstPos);
    if (opts.lane !== undefined) {
        const bottomY = opts.drawingBottomY ?? Math.max(srcPos.y, dstPos.y) + TILE_H;
        return loopArcPoints(a, b, loopChannelY(bottomY, opts.lane), opts.lane);
    }
    const bends = opts.bends;
    if (!bends || bends.length < 2) return null;
    // The engine attaches edges at the tile's mid-height; substitute the real ports
    // (which sit around the header) so the wire meets the rendered port dots.
    return dedupePoints([a, ...bends.slice(1, -1), b]);
}

/** An SVG path through drawn points, straight segment by segment. */
export function polylinePathD(points: LayoutPoint[]): string {
    return points.map((p, i) => `${i === 0 ? "M" : "L"} ${p.x} ${p.y}`).join(" ");
}
