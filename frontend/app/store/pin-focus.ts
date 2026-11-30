// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which pane a pane command (pin, unpin) acts on from the keyboard or the palette. A pinned pane belongs to the pin shelf
// tab's layout, not to the tab that is showing, so a pane focused in the pin band is not the active tab's focused node.

import { atoms } from "@/app/store/global";
import { getLayoutModelForStaticTab, peekLayoutModelForTab } from "@/layout/lib/layoutModelHooks";

/** Whether keyboard focus is inside the pin band. */
function focusInBand(): boolean {
    return document.activeElement?.closest("[data-pin-band]") != null;
}

/** The block id of the focused pane: the one in the pin band when focus is there, else the showing tab's focused pane. */
export function focusedPaneBlockId(): string | undefined {
    const shelfTabId = atoms.workspace()?.pinshelftabid;
    const shelf = shelfTabId && focusInBand() ? peekLayoutModelForTab(shelfTabId) : undefined;
    const model = shelf ?? getLayoutModelForStaticTab();
    return model.focusedNode?.()?.data?.blockId;
}
