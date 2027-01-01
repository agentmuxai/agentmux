// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Block creation / layout actions — split out of global.ts. Import them from
// here: global.ts does not re-export them (that kept global.ts in an import
// cycle; scripts/RATCHETS.md).

import {
    getLayoutModelForStaticTab,
    LayoutTreeActionType,
    LayoutTreeInsertNodeAction,
    newLayoutNode,
} from "@/layout/index";
import {
    LayoutTreeReplaceNodeAction,
    LayoutTreeSplitHorizontalAction,
    LayoutTreeSplitVerticalAction,
} from "@/layout/lib/types";
import { isEffectivelyMinimized } from "@/layout/lib/layoutInvariants";
import { MinNodeSizePx } from "@/layout/lib/layoutConstants";
import { takeFloatRequest } from "./float-modifier";
import { notePaneOpen } from "./pane-open-marks";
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
    minSizePx: number
): SplitOrientation {
    const candidates: SplitCandidate[] = [
        {
            orientation: "horizontal",
            usable: (rect.width - gapPx) / 2 >= minSizePx && rect.height >= minSizePx,
            ...splitQuality((rect.width - gapPx) / 2, rect.height),
        },
        {
            orientation: "vertical",
            usable: rect.width >= minSizePx && (rect.height - gapPx) / 2 >= minSizePx,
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

export async function createNewAgentBlock(blockDef: BlockDef): Promise<string> {
    const layoutModel = getLayoutModelForStaticTab();
    const floatRequested = takeFloatRequest();
    const focusedNode = layoutModel.focusedNode?.();
    const targetBlockId = focusedNode?.data?.blockId;
    const targetNode = targetBlockId ? layoutModel.getNodeByBlockId(targetBlockId) : undefined;
    const targetRect = targetNode?.id == null ? undefined : layoutModel.getNodeRectById(targetNode.id);
    if (
        floatRequested ||
        !targetBlockId ||
        !targetNode ||
        !targetRect ||
        isEffectivelyMinimized(targetNode) ||
        layoutModel.treeState?.magnifiedNodeId
    ) {
        return createBlock(blockDef, false, false, floatRequested);
    }

    const orientation = bestFitSplitOrientation(targetRect, layoutModel.gapSizePx(), MinNodeSizePx);
    if (orientation === "horizontal") return createBlockSplitHorizontally(blockDef, targetBlockId, "after");
    return createBlockSplitVertically(blockDef, targetBlockId, "after");
}

export async function createBlockSplitHorizontally(
    blockDef: BlockDef,
    targetBlockId: string,
    position: "before" | "after"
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
    };
    layoutModel.treeReducer(splitAction);
    return newBlockId;
}

export async function createBlockSplitVertically(
    blockDef: BlockDef,
    targetBlockId: string,
    position: "before" | "after"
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

export async function replaceBlock(blockId: string, blockDef: BlockDef, focus: boolean): Promise<string> {
    const layoutModel = getLayoutModelForStaticTab();
    const rtOpts: RuntimeOpts = { termsize: { rows: 25, cols: 80 } };
    const newBlockId = await ObjectService.CreateBlock(blockDef, rtOpts);
    recordBlockOpened(blockDef);
    setTimeout(() => {
        fireAndForget(() => ObjectService.DeleteBlock(blockId));
    }, 300);
    const targetNodeId = layoutModel.getNodeByBlockId(blockId)?.id;
    if (targetNodeId == null) throw new Error(`targetNodeId not found for blockId: ${blockId}`);
    const replaceNodeAction: LayoutTreeReplaceNodeAction = {
        type: LayoutTreeActionType.ReplaceNode,
        targetNodeId,
        newNode: newLayoutNode(undefined, undefined, undefined, { blockId: newBlockId }),
        focused: focus,
    };
    layoutModel.treeReducer(replaceNodeAction);
    return newBlockId;
}

