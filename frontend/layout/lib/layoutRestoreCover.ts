// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Ending a maximize behind one cover over the whole window tab: the window-tab switch's cover
 * (store/tab-switch-cover.ts), so coming back from a maximized pane looks like coming back to a tab. The panes behind
 * it come back and redraw (an agent's transcript hides while it catches up, a browser pane's page is put back), and
 * the cover fades once when they have settled (workspace.tsx), so no pane is seen doing that by itself.
 *
 * Maximizing, closing the maximized pane and minimizing it are not covered, nor is a new pane ending the maximize.
 */

import { atoms } from "@/app/store/global";
import { beginTabSwitchCover, tabSwitchCover } from "@/app/store/tab-switch-cover";
import { afterControlPaint, deferToAfterPaint } from "./controls/controlPath";
import { findNode } from "./layoutNode";
import type { LayoutModel } from "./layoutModel";

/** The tab to cover when `nodeId`'s maximize ends, or nothing when there is no cover to put up. */
function coverableTab(model: LayoutModel, nodeId: string): string | undefined {
    // A floating pane is not in the tree: its restore brings no pane back.
    if (model.magnifiedNodeId !== nodeId || !findNode(model.treeState?.rootNode, nodeId)) return undefined;
    const tabId = model.tabAtom?.()?.oid;
    // A tab not on screen would never settle under a cover; a cover already up does the job.
    if (tabId == null || tabId !== atoms.activeTabId() || tabSwitchCover().phase === "covered") return undefined;
    return tabId;
}

/**
 * Makes `change`, which ends the maximize of `nodeId`, behind the cover. The cover is up in this task; `change`
 * follows the frame that draws it, or is made here with `now`, for a caller that reads the layout right after.
 * With nothing to cover, `change` is just made.
 */
export function restoreBehindCover(model: LayoutModel, nodeId: string, change: () => void, opts: { now?: boolean } = {}): void {
    const tabId = coverableTab(model, nodeId);
    if (tabId == null) {
        change();
        return;
    }
    // No target yet, so nothing waits for the tab to settle before the change is made.
    const gen = beginTabSwitchCover(null);
    const run = () => {
        try {
            // Ended meanwhile (a second key press, a close): a toggle would maximize it again.
            if (model.magnifiedNodeId === nodeId) change();
        } finally {
            // Only now is the tab what it will be: from here the workspace waits for it.
            if (tabSwitchCover().gen === gen) beginTabSwitchCover(tabId, { waitShows: true });
        }
    };
    if (opts.now) run();
    else deferToAfterPaint(() => afterControlPaint(model, `restore:${nodeId}`, run));
}

/** A maximize toggle from outside the pane's header (shortcut, palette, Escape, backdrop): ending one is covered. */
export function toggleMaximize(model: LayoutModel, nodeId: string): void {
    restoreBehindCover(model, nodeId, () => model.magnifyNodeToggle(nodeId));
}

/** Ends a maximize because another pane is being shown: in this task, and without moving the focus. */
export function unmaximizeToShow(model: LayoutModel, nodeId: string): void {
    restoreBehindCover(model, nodeId, () => model.magnifyNodeToggle(nodeId, true, false), { now: true });
}
