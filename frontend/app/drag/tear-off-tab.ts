// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A window tab dragged out of its window, for the cross-window drag monitors.

import { WorkspaceService } from "@/app/store/services";
import { Logger } from "@/util/logger";

/**
 * Moves a tab into a workspace of its own and opens a window on it with `open`. A window that can't be opened puts
 * the tab back where it was: `open` must reject only when no window create was posted (`openTearOffWindow`), so
 * that no window can still arrive for the workspace.
 */
export async function tearOffTabToWindow(
    tabId: string,
    source: Pick<Workspace, "oid" | "tabids" | "pinnedtabids">,
    open: (newWsId: string) => Promise<unknown>
): Promise<void> {
    // Where it was, read before the move changes the source. A pinned tab's index is in the pinned list.
    const pinnedIndex = (source.pinnedtabids ?? []).indexOf(tabId);
    const wasPinned = pinnedIndex >= 0;
    const index = wasPinned ? pinnedIndex : Math.max(0, (source.tabids ?? []).indexOf(tabId));
    const newWsId = await WorkspaceService.TearOffTab(tabId, source.oid);
    if (!newWsId) return;
    try {
        await open(newWsId);
    } catch (e) {
        Logger.warn("dnd:cross", "tear-off window did not open; putting the tab back", { tabId, newWsId });
        await WorkspaceService.RestoreTornOffTab(tabId, newWsId, source.oid, index, wasPinned);
        throw e;
    }
}
