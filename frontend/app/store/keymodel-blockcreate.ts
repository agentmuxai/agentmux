// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { paneTabCapability } from "@/app/store/pane-tab-registry";
import { shortcutsSplitBlockDef } from "@/app/store/split-block-def";
import { getSettingsKeyAtom, MOS } from "@/app/store/global";
import {
    createNewPaneBlock,
    createBlockSplitHorizontally,
    createBlockSplitVertically,
} from "@/app/store/block-layout-actions";
import { getLayoutModelForStaticTab } from "@/layout/index";
import { inPinnedPaneOverAnotherTab } from "@/app/store/pin-focus";
import { dockFocusedToSide } from "@/layout/lib/layoutKeyboard";

function getDefaultNewBlockDef(): BlockDef {
    const adnbAtom = getSettingsKeyAtom("app:defaultnewblock");
    const adnb = adnbAtom() ?? "term";
    // `launcher` is the Shortcuts pane's old name.
    if (adnb == "shortcuts" || adnb == "launcher") {
        return {
            meta: {
                view: "shortcuts",
            },
        };
    }
    // "term", blank, anything else, fall back to terminal
    const termBlockDef: BlockDef = {
        meta: {
            view: "term",
            controller: "shell",
        },
    };
    const layoutModel = getLayoutModelForStaticTab();
    const focusedNode = layoutModel.focusedNode?.();
    if (focusedNode != null) {
        const blockAtom = MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", focusedNode.data?.blockId));
        const blockData = blockAtom();
        if (paneTabCapability(blockData?.meta?.view, "sharesCwd")) {
            if (blockData?.meta?.["cmd:cwd"] != null) {
                termBlockDef.meta["cmd:cwd"] = blockData.meta["cmd:cwd"];
            }
        }
        if (blockData?.meta?.connection != null) {
            termBlockDef.meta.connection = blockData.meta.connection;
        }
    }
    return termBlockDef;
}

function focusedBlock(blockId: string): Block | undefined {
    return MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))();
}

export async function handleCmdN() {
    const blockDef = getDefaultNewBlockDef();
    await createNewPaneBlock(blockDef);
}

/** Dock the focused pane to a side (the chord and the palette entry). The pinned pane drawn over another tab belongs to a tab
 *  that is not showing, and the showing tab's own focused pane is not the one the person is working in, so nothing moves
 *  there (the pane menu does not offer it either). True: the key is handled. */
export function dockFocusedPane(side: "left" | "right"): boolean {
    if (inPinnedPaneOverAnotherTab()) return true;
    return dockFocusedToSide(getLayoutModelForStaticTab(), side);
}

export async function handleSplitHorizontal(position: "before" | "after") {
    // The pinned pane drawn over another tab is a pane of its own tab: a split would open in a tab that is not showing, so
    // it is not offered there.
    if (inPinnedPaneOverAnotherTab()) return;
    const layoutModel = getLayoutModelForStaticTab();
    const focusedNode = layoutModel.focusedNode?.();
    if (focusedNode == null) {
        return;
    }
    const blockDef = shortcutsSplitBlockDef(focusedBlock(focusedNode.data.blockId), getDefaultNewBlockDef);
    await createBlockSplitHorizontally(blockDef, focusedNode.data.blockId, position);
}

export async function handleSplitVertical(position: "before" | "after") {
    if (inPinnedPaneOverAnotherTab()) return;
    const layoutModel = getLayoutModelForStaticTab();
    const focusedNode = layoutModel.focusedNode?.();
    if (focusedNode == null) {
        return;
    }
    const blockDef = shortcutsSplitBlockDef(focusedBlock(focusedNode.data.blockId), getDefaultNewBlockDef);
    await createBlockSplitVertically(blockDef, focusedNode.data.blockId, position);
}
