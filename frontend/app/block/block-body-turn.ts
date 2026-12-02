// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PaneReadiness } from "@/app/store/pane-readiness";
import { useWindowTabId } from "@/app/workspace/window-tab-visibility";
import { createEffect, type Accessor } from "solid-js";
import { giveBlockFocus } from "@/app/store/focusManager";
import { useBodyTurn } from "./mount-turns";

/**
 * Whether a pane's body may render yet (mount-turns.ts). A body that has to wait holds the pane's cover through a
 * `tab-turn` gate until it has painted, two frames after its turn opened, and takes the caret then if the pane has
 * focus: a focus on a body that skips rendering does not take.
 */
export function useBlockBodyTurn(
    nodeModel: { blockId: string; isFocused?: () => boolean },
    readiness: PaneReadiness,
    windowTabDisplayed: Accessor<boolean>,
    preview?: boolean
): Accessor<boolean> {
    const open = preview ? () => true : useBodyTurn(useWindowTabId(), windowTabDisplayed, () => nodeModel.isFocused?.() === true);
    if (open()) return open;
    const releaseTurnGate = readiness.gate("tab-turn");
    createEffect(() => {
        if (!open()) return;
        if (nodeModel.isFocused?.()) giveBlockFocus(nodeModel.blockId);
        requestAnimationFrame(() => requestAnimationFrame(releaseTurnGate));
    });
    return open;
}
