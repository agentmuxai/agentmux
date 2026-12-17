// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pane header's Minimize, Maximize and Close, each through `runControl`
 * (docs/specs/SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md §2). A handler here writes the visible
 * state and returns; the layout's send to srv and its caret move follow the paint (controlPath.ts). A pane type adds
 * work through `afterControlPaint`, never in front of these. `scripts/check-instant-path.mjs` reads this folder.
 */

import { getObjectValue, makeORef } from "@/app/store/mos";
import { beginControlMark, endControlMark } from "../layoutControlMark";
import { findNode } from "../layoutNode";
import { beginRestorePreview, endRestorePreview } from "../layoutRestorePreview";
import type { LayoutModel } from "../layoutModel";
import { afterControlPaint, runControl } from "./controlPath";

/** The kind of pane for the timing line, from the store. */
export function paneKindOf(model: LayoutModel, nodeid: string): string {
    const data = findNode(model.treeState.rootNode, nodeid)?.data;
    const blockId = data?.activeBlockId || data?.blockId;
    return (blockId && getObjectValue<Block>(makeORef("block", blockId))?.meta?.view) || "unknown";
}

/**
 * The pane's tile dims in this click's frame (opacity only: no read of the page), and `change`, the layout change the
 * click asks for, is made after the frame that draws the dim, in a task of its own, as a close's tree change is. That
 * change gives every pane its new size, which is what makes the frame after a click slow; without the dim the page shows
 * nothing until that frame is drawn. A second click on the same control before the frame replaces the first.
 * A pane that is not in the tree (a floating one) has no tile to dim: its change is made at once. So is a chip's restore:
 * its tile is not the pane the person sees, and dimming it would only dip the pane that then opens in its place.
 */
function markThenChange(model: LayoutModel, nodeid: string, action: string, change: () => void): void {
    const node = findNode(model.treeState.rootNode, nodeid);
    if (!node || node.minimized) {
        change();
        return;
    }
    beginControlMark(model, nodeid);
    afterControlPaint(model, `${action}:${nodeid}`, () => {
        // The mark ends after the change, so a ghost that takes the pane's place carries on from the dim (tilelayout-shared.tsx).
        try {
            change();
        } finally {
            endControlMark(model, nodeid);
        }
    });
}

/**
 * Restore from a maximize: the restored layout is drawn in this click's frame, every pane as its frame with the blank
 * loading logo (layoutRestorePreview.ts: a flag, no layout read), and `restoreMaximizedNode`, the change that gives every
 * pane back, is made after the frame that draws it. The panes' own content was only hidden and is still mounted: it shows
 * when the change is made. A pane that is not in the tree (a floating one) has no tile to restore into: its change is made at once.
 */
function restoreThenChange(model: LayoutModel, nodeid: string): void {
    if (!findNode(model.treeState.rootNode, nodeid)) {
        model.restoreMaximizedNode(nodeid);
        return;
    }
    beginRestorePreview(model);
    afterControlPaint(model, `restore:${nodeid}`, () => {
        try {
            model.restoreMaximizedNode(nodeid);
        } finally {
            endRestorePreview(model);
        }
    });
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
        // even for a chip that was maximized (its Minimize, below, keeps it a chip). A maximized pane's tile is not on
        // screen, so there is nothing to dim: the restored layout is previewed in the click (restoreThenChange) and the change
        // follows the paint. Maximizing dims the tile first.
        toggleMagnify: () =>
            runControl({
                action: "maximize",
                kind,
                apply: () =>
                    model.localTreeStateAtom().magnifiedNodeId === nodeid
                        ? restoreThenChange(model, nodeid)
                        : markThenChange(model, nodeid, "maximize", () => model.magnifyNodeToggle(nodeid)),
            }),
        // While maximized the header's button reads "Minimize" even for a chip that was
        // maximized, so it must not restore it; every other caller toggles. Out of the maximized pane the change is
        // made in the click (no tile to dim); on a tile it follows the dim.
        toggleMinimize: (opts) =>
            runControl({
                action: "minimize",
                kind,
                apply: () =>
                    model.localTreeStateAtom().magnifiedNodeId === nodeid
                        ? model.collapseMaximizedNode(nodeid, opts)
                        : markThenChange(model, nodeid, "minimize", () => model.minimizeNodeToggle(nodeid, opts)),
            }),
    };
}
