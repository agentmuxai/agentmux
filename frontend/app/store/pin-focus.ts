// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which layout a pane command (close, magnify, pin, unpin) acts on from the keyboard or the palette. A pinned pane belongs
// to the pin shelf tab's layout, not to the tab that is showing, so a pane focused in the pin band is not the active
// tab's focused node.

import { atoms } from "@/app/store/global";
import { inPinBand } from "@/app/store/pin-region";
import { getLayoutModelForStaticTab, peekLayoutModelForTab } from "@/layout/lib/layoutModelHooks";

/** The pin shelf's layout model when keyboard focus is in the pin band, else undefined. */
export function bandLayoutModelInFocus(): ReturnType<typeof getLayoutModelForStaticTab> | undefined {
    const shelfTabId = atoms.workspace?.()?.pinshelftabid;
    return shelfTabId && inPinBand() ? peekLayoutModelForTab(shelfTabId) : undefined;
}

/** The layout of the focused pane: the pin band's when focus is there, else the showing tab's. */
export function focusedLayoutModel(): ReturnType<typeof getLayoutModelForStaticTab> {
    return bandLayoutModelInFocus() ?? getLayoutModelForStaticTab();
}

/** The block id of the focused pane. */
export function focusedPaneBlockId(): string | undefined {
    return focusedLayoutModel().focusedNode?.()?.data?.blockId;
}
