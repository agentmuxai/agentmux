// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which layout a pane command (close, magnify, pin, unpin) acts on from the keyboard or the palette, and which pane the
// caret belongs to. A pinned pane is a pane of its own tab's layout and is drawn over the other tabs: while the person
// works in it there, it is not the showing tab's focused node.

import { atoms } from "@/app/store/global";
import { workedPaneBlockId } from "@/app/store/pin-region";
import { pinnedPane, type PinnedPane } from "@/app/store/pin-state";
import { getLayoutModelForStaticTab, peekLayoutModelForTab } from "@/layout/lib/layoutModelHooks";

/** The pinned pane, when it is the pane the person is working in. */
function workedPinnedPane(): PinnedPane | null {
    const pane = pinnedPane();
    const worked = pane ? workedPaneBlockId() : null;
    return pane && worked != null && pane.members.includes(worked) ? pane : null;
}

/** The layout of the pinned pane's own tab when the person is working in the pinned pane, else undefined. In its own tab
 *  that is the showing tab's layout. */
export function pinnedLayoutModelInFocus(): ReturnType<typeof getLayoutModelForStaticTab> | undefined {
    const pane = workedPinnedPane();
    return pane ? peekLayoutModelForTab(pane.tabId) : undefined;
}

/** Whether the person is working in the pinned pane while a tab that is not its own is showing. */
export function inPinnedPaneOverAnotherTab(): boolean {
    const pane = workedPinnedPane();
    return pane != null && pane.tabId !== atoms.activeTabId();
}

/** The layout of the pane the person is working in: the pinned pane's own tab's, else the showing tab's. */
export function focusedLayoutModel(): ReturnType<typeof getLayoutModelForStaticTab> {
    return pinnedLayoutModelInFocus() ?? getLayoutModelForStaticTab();
}

/** The pinned pane's showing tab, when the person is working in the pinned pane. */
export function pinnedBlockInFocus(): string | undefined {
    const pane = workedPinnedPane();
    return pane ? (pane.shownBlockId ?? pane.blockId) : undefined;
}

/** The block id of the pane the person is working in; for a pinned pane with several tabs, the tab that shows. */
export function focusedPaneBlockId(): string | undefined {
    return pinnedBlockInFocus() ?? getLayoutModelForStaticTab().focusedNode?.()?.data?.blockId;
}
