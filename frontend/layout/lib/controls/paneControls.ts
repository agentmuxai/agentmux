// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pane header's Minimize, Maximize and Close, each through `runControl`
 * (docs/specs/SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md §2). A handler here writes the visible
 * state and returns; the layout's send to srv and its caret move follow the paint (controlPath.ts). A pane type adds
 * work through `afterControlPaint`, never in front of these. `scripts/check-instant-path.mjs` reads this folder.
 */

import { getObjectValue, makeORef } from "@/app/store/mos";
import { findNode } from "../layoutNode";
import type { LayoutModel } from "../layoutModel";
import { runControl } from "./controlPath";

/** The kind of pane for the timing line, from the store. */
export function paneKindOf(model: LayoutModel, nodeid: string): string {
    const data = findNode(model.treeState.rootNode, nodeid)?.data;
    const blockId = data?.activeBlockId || data?.blockId;
    return (blockId && getObjectValue<Block>(makeORef("block", blockId))?.meta?.view) || "unknown";
}

export interface PaneControlHandlers {
    onClose: () => void;
    toggleMagnify: () => void;
    toggleMinimize: (opts?: { chip?: boolean }) => void;
}

export function paneControlHandlers(model: LayoutModel, nodeid: string): PaneControlHandlers {
    const kind = () => paneKindOf(model, nodeid);
    return {
        // The pane says "Closing" in this click; it leaves the layout in a task that has no srv call in front of it.
        onClose: () =>
            runControl({
                action: "close",
                kind,
                apply: () => {
                    model.closeNode(nodeid, { paintFirst: true }).catch((err) => console.error("[layout] closing the pane failed", err));
                },
            }),
        // While maximized the header's button reads "Restore": back to the pane's tile, expanded,
        // even for a chip that was maximized (its Minimize, below, keeps it a chip).
        toggleMagnify: () =>
            runControl({
                action: "maximize",
                kind,
                apply: () =>
                    model.localTreeStateAtom().magnifiedNodeId === nodeid ? model.restoreMaximizedNode(nodeid) : model.magnifyNodeToggle(nodeid),
            }),
        // While maximized the header's button reads "Minimize" even for a chip that was
        // maximized, so it must not restore it; every other caller toggles.
        toggleMinimize: (opts) =>
            runControl({
                action: "minimize",
                kind,
                apply: () =>
                    model.localTreeStateAtom().magnifiedNodeId === nodeid
                        ? model.collapseMaximizedNode(nodeid, opts)
                        : model.minimizeNodeToggle(nodeid, opts),
            }),
    };
}
