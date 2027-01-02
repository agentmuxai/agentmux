// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Block creation / layout actions — split out of global.ts. Import them from
// here: global.ts does not re-export them (that kept global.ts in an import
// cycle; scripts/RATCHETS.md).

import {
    closeBlockInStack,
    getLayoutModelForStaticTab,
    LayoutTreeActionType,
    LayoutTreeInsertNodeAction,
    moveBlockInStack,
    newLayoutNode,
    openBlockInStack,
} from "@/layout/index";
import { peekLayoutModelForTab } from "@/layout/lib/layoutModelHooks";
import { effectiveStack } from "@/layout/lib/stackMembers";
import {
    LayoutTreeReplaceNodeAction,
    LayoutTreeSplitHorizontalAction,
    LayoutTreeSplitVerticalAction,
} from "@/layout/lib/types";
import { isEffectivelyMinimized } from "@/layout/lib/layoutInvariants";
import { FlexDirection } from "@/layout/lib/types";
import { isBrowserBlock, MinBrowserPaneWidthPx, MinNodeSizePx, minExtentPx } from "@/layout/lib/layoutResize";
import { takeFloatRequest } from "./float-modifier";
import { notePaneOpen } from "./pane-open-marks";
import { pinPane, unpinPane } from "./pin-actions";
import { pinnedPane } from "./pin-state";
import { recordBlockOpened } from "./shortcuts-recent";
import { fireAndForget } from "@/util/util";
import { ObjectService } from "./services";

type SplitOrientation = "horizontal" | "vertical";

interface SplitCandidate {
    orientation: SplitOrientation;
    usable: boolean;
    distortion: number;
}

/**
 * Choose the split that keeps both halves usable and closest to square.
 * The input order is intentional: equal candidates always split left/right.
 */
export function bestFitSplitOrientation(
    rect: Pick<Dimensions, "width" | "height">,
    gapPx: number,
    minWidthPx: number,
    minHeightPx = minWidthPx
): SplitOrientation {
    const candidates: SplitCandidate[] = [
        {
            orientation: "horizontal",
            usable: (rect.width - gapPx) / 2 >= minWidthPx && rect.height >= minHeightPx,
            ...splitQuality((rect.width - gapPx) / 2, rect.height),
        },
        {
            orientation: "vertical",
            usable: rect.width >= minWidthPx && (rect.height - gapPx) / 2 >= minHeightPx,
            ...splitQuality(rect.width, (rect.height - gapPx) / 2),
        },
    ];
    return candidates
        .sort((a, b) => Number(b.usable) - Number(a.usable) || a.distortion - b.distortion)[0]
        .orientation;
}

function splitQuality(width: number, height: number): Pick<SplitCandidate, "distortion"> {
    if (width <= 0 || height <= 0) return { distortion: Number.POSITIVE_INFINITY };
    const ratio = width / height;
    return { distortion: Math.max(ratio, 1 / ratio) };
}

/** Open a person-requested pane beside the focused pane when the layout permits it. */
export async function createNewPaneBlock(blockDef: BlockDef): Promise<string> {
    const layoutModel = getLayoutModelForStaticTab();
    const floatRequested = takeFloatRequest();
    const magnifiedNodeId = layoutModel.treeState?.magnifiedNodeId;
    let focusedNode = layoutModel.focusedNode?.();
    let targetBlockId = focusedNode?.data?.blockId;
    let targetNode = targetBlockId ? layoutModel.getNodeByBlockId(targetBlockId) : undefined;
    let targetRect = targetNode?.id == null ? undefined : layoutModel.getNodeRectById(targetNode.id);
    if (floatRequested) return createBlock(blockDef, false, false, true);
    if (magnifiedNodeId && (!targetNode || !targetRect)) {
        const blockId = await createBlock(blockDef);
        if (layoutModel.treeState?.magnifiedNodeId === magnifiedNodeId) layoutModel.magnifyNodeToggle(magnifiedNodeId, true, false);
        return blockId;
    }
    if (magnifiedNodeId) {
        layoutModel.magnifyNodeToggle(magnifiedNodeId, true, false);
        focusedNode = layoutModel.focusedNode?.();
        targetBlockId = focusedNode?.data?.blockId;
        targetNode = targetBlockId ? layoutModel.getNodeByBlockId(targetBlockId) : undefined;
        targetRect = targetNode?.id == null ? undefined : layoutModel.getNodeRectById(targetNode.id);
    }
    if (
        !targetBlockId ||
        !targetNode ||
        !targetRect ||
        isEffectivelyMinimized(targetNode)
    ) {
        return createBlock(blockDef);
    }

    const gapPx = layoutModel.gapSizePx();
    const minWidthPx = Math.max(
        minExtentPx(targetNode, FlexDirection.Row, isBrowserBlock, gapPx),
        blockDef.meta?.view === "browser" ? MinBrowserPaneWidthPx + gapPx : MinNodeSizePx
    );
    const minHeightPx = Math.max(minExtentPx(targetNode, FlexDirection.Column, isBrowserBlock, gapPx), MinNodeSizePx);
    const orientation = bestFitSplitOrientation(targetRect, gapPx, minWidthPx, minHeightPx);
    if (orientation === "horizontal") return createBlockSplitHorizontally(blockDef, targetBlockId, "after", 0.5);
    return createBlockSplitVertically(blockDef, targetBlockId, "after", 0.5);
}

export async function createBlockSplitHorizontally(
    blockDef: BlockDef,
    targetBlockId: string,
    position: "before" | "after",
    sizeFraction?: number
): Promise<string> {
    const layoutModel = getLayoutModelForStaticTab();
    // Before the block exists: a target that is not a pane of the showing tab (the pinned pane of another tab, drawn over it) must not leave a block behind.
    const targetNodeId = layoutModel.getNodeByBlockId(targetBlockId)?.id;
    if (targetNodeId == null) throw new Error(`targetNodeId not found for blockId: ${targetBlockId}`);
    const rtOpts: RuntimeOpts = { termsize: { rows: 25, cols: 80 } };
    const startedAt = performance.now();
    const newBlockId = await ObjectService.CreateBlock(blockDef, rtOpts);
    notePaneOpen(newBlockId, startedAt);
    recordBlockOpened(blockDef);
    const splitAction: LayoutTreeSplitHorizontalAction = {
        type: LayoutTreeActionType.SplitHorizontal,
        targetNodeId,
        newNode: newLayoutNode(undefined, undefined, undefined, { blockId: newBlockId }),
        position,
        focused: true,
        sizeFraction,
    };
    layoutModel.treeReducer(splitAction);
    return newBlockId;
}

export async function createBlockSplitVertically(
    blockDef: BlockDef,
    targetBlockId: string,
    position: "before" | "after",
    sizeFraction?: number
): Promise<string> {
    const layoutModel = getLayoutModelForStaticTab();
    // Before the block exists: a target that is not a pane of the showing tab (the pinned pane of another tab, drawn over it) must not leave a block behind.
    const targetNodeId = layoutModel.getNodeByBlockId(targetBlockId)?.id;
    if (targetNodeId == null) throw new Error(`targetNodeId not found for blockId: ${targetBlockId}`);
    const rtOpts: RuntimeOpts = { termsize: { rows: 25, cols: 80 } };
    const startedAt = performance.now();
    const newBlockId = await ObjectService.CreateBlock(blockDef, rtOpts);
    notePaneOpen(newBlockId, startedAt);
    recordBlockOpened(blockDef);
    const splitAction: LayoutTreeSplitVerticalAction = {
        type: LayoutTreeActionType.SplitVertical,
        targetNodeId,
        newNode: newLayoutNode(undefined, undefined, undefined, { blockId: newBlockId }),
        position,
        focused: true,
        sizeFraction,
    };
    layoutModel.treeReducer(splitAction);
    return newBlockId;
}

export async function createBlock(
    blockDef: BlockDef,
    magnified = false,
    ephemeral = false,
    floatRequestTaken = false
): Promise<string> {
    // Opened by a Ctrl+click (Cmd on macOS): a floating window instead of a split (float-modifier.ts).
    if (!ephemeral && !magnified && (floatRequestTaken || takeFloatRequest())) {
        const floating = await (await import("./open-floating")).openBlockFloating(blockDef);
        if (floating) {
            recordBlockOpened(blockDef);
            return floating;
        }
    }
    const layoutModel = getLayoutModelForStaticTab();
    const rtOpts: RuntimeOpts = { termsize: { rows: 25, cols: 80 } };
    const startedAt = performance.now();
    const blockId = await ObjectService.CreateBlock(blockDef, rtOpts);
    notePaneOpen(blockId, startedAt);
    recordBlockOpened(blockDef);
    if (ephemeral) {
        layoutModel.newEphemeralNode(blockId);
        return blockId;
    }
    const insertNodeAction: LayoutTreeInsertNodeAction = {
        type: LayoutTreeActionType.InsertNode,
        node: newLayoutNode(undefined, undefined, undefined, { blockId }),
        magnified,
        focused: true,
    };
    layoutModel.treeReducer(insertNodeAction);
    return blockId;
}

/** The layout that holds `blockId`: the showing tab's, or the pinned pane's own tab's (with that tab's id), since the
 *  pinned pane is drawn over the other tabs. */
function layoutHolding(blockId: string) {
    const showing = getLayoutModelForStaticTab();
    const nodeId = showing.getNodeByBlockId(blockId)?.id;
    if (nodeId != null) return { layoutModel: showing, nodeId, tabId: undefined };
    const pane = pinnedPane();
    if (!pane?.members.includes(blockId)) return null;
    const home = peekLayoutModelForTab(pane.tabId);
    const homeNodeId = home?.getNodeByBlockId(blockId)?.id;
    return home && homeNodeId != null ? { layoutModel: home, nodeId: homeNodeId, tabId: pane.tabId } : null;
}

/** Every tab of the pane that holds `blockId`. */
export function tabsOfPane(blockId: string): string[] {
    const data = layoutHolding(blockId)?.layoutModel.getNodeByBlockId(blockId)?.data;
    return data ? effectiveStack(data) : [blockId];
}

/** `replaceBlock` for one tab of a pane with several: the new block joins the pane as a tab in the old one's place and
 *  the old one closes, so the other tabs stay where they are. The person has been asked already, so the close asks nothing more. */
async function replaceTabOfPane(
    holder: NonNullable<ReturnType<typeof layoutHolding>>,
    blockId: string,
    blockDef: BlockDef
): Promise<string> {
    const { layoutModel, nodeId } = holder;
    const newBlockId = await openBlockInStack(layoutModel, { blockId }, String(blockDef.meta?.view), blockDef.meta as MetaType);
    if (newBlockId == null) throw new Error(`targetNodeId not found for blockId: ${blockId}`);
    recordBlockOpened(blockDef);
    // In the old tab's place, not at the end of the strip.
    moveBlockInStack(layoutModel, newBlockId, blockId, "before", true);
    // The pin moves before its block goes.
    if (pinnedPane()?.blockId === blockId) {
        await unpinPane(blockId);
        await pinPane(newBlockId);
    }
    await closeBlockInStack(layoutModel, nodeId, blockId, { confirmed: true });
    return newBlockId;
}

export async function replaceBlock(blockId: string, blockDef: BlockDef, focus: boolean): Promise<string> {
    // Before anything is created or deleted: a block no layout holds is left as it is.
    const holder = layoutHolding(blockId);
    if (holder == null) throw new Error(`targetNodeId not found for blockId: ${blockId}`);
    if (tabsOfPane(blockId).length > 1) return replaceTabOfPane(holder, blockId, blockDef);
    const { layoutModel, nodeId: targetNodeId, tabId } = holder;
    // The block the pin is on, when the pane replaced is the pinned one: in a pane with several tabs it may be
    // another tab than the one replaced.
    const pane = pinnedPane();
    const pinnedBlock = pane?.members.includes(blockId) ? pane.blockId : undefined;
    const rtOpts: RuntimeOpts = { termsize: { rows: 25, cols: 80 } };
    const newBlockId = tabId
        ? await ObjectService.CreateBlock(blockDef, rtOpts, tabId)
        : await ObjectService.CreateBlock(blockDef, rtOpts);
    recordBlockOpened(blockDef);
    const replaceNodeAction: LayoutTreeReplaceNodeAction = {
        type: LayoutTreeActionType.ReplaceNode,
        targetNodeId,
        newNode: newLayoutNode(undefined, undefined, undefined, { blockId: newBlockId }),
        focused: focus,
    };
    layoutModel.treeReducer(replaceNodeAction);
    // The pin is on a block: move it to the new one, so the pane stays pinned.
    if (pinnedBlock) {
        await unpinPane(pinnedBlock);
        await pinPane(newBlockId);
    }
    setTimeout(() => {
        fireAndForget(() => ObjectService.DeleteBlock(blockId));
    }, 300);
    return newBlockId;
}

