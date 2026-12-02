// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PaneReadiness } from "@/app/store/pane-readiness";
import { useWindowTabId } from "@/app/workspace/window-tab-visibility";
import { createEffect, type Accessor } from "solid-js";
import { giveBlockFocus } from "@/app/store/focusManager";
import { paneIsPinned } from "@/app/store/pin-state";
import { useBodyTurn } from "./mount-turns";
import { usePaneTabVisibility } from "./pane-tab-visibility";

/**
 * Whether a pane's body may render yet (mount-turns.ts). A body that has to wait holds the pane's cover through a
 * `tab-turn` gate until it has painted, two frames after its turn opened, and takes the caret then if the pane has
 * focus and is the member of its pane stack that shows (a dormant member shares the leaf's focus, and must not take
 * it): a focus on a body that skips rendering does not take.
 */
export function useBlockBodyTurn(
    nodeModel: { blockId: string; isFocused?: () => boolean },
    readiness: PaneReadiness,
    windowTabDisplayed: Accessor<boolean>,
    preview?: boolean
): Accessor<boolean> {
    // A pinned pane is on screen whichever tab shows (pin-layer.tsx), so "its tab is displayed" is true for it in a tab
    // that never was: its body opens at once, and it does not start or end the turns of its tab's other panes.
    const pinned = () => !preview && paneIsPinned(nodeModel.blockId);
    const turn = preview ? () => true : useBodyTurn(useWindowTabId(), () => windowTabDisplayed() && !pinned(), () => nodeModel.isFocused?.() === true);
    const open = () => turn() || pinned();
    if (open()) return open;
    const visibility = usePaneTabVisibility(nodeModel.blockId);
    const releaseTurnGate = readiness.gate("tab-turn");
    createEffect(() => {
        if (!open()) return;
        if (nodeModel.isFocused?.() && visibility() === "active") giveBlockFocus(nodeModel.blockId);
        requestAnimationFrame(() => requestAnimationFrame(releaseTurnGate));
    });
    return open;
}
