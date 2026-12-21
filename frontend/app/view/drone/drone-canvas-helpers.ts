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
import { displayedPosition, type DroneViewModel } from "./drone-model";
import type { BlockKind, FlowNode } from "./drone-types";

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
