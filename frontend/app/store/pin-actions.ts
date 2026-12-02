// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Pinning a pane to its window, and unpinning it (docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md §9). The server
// does the work and owns the rules (`PinBlockToWindow`, `UnpinBlockFromWindow`): the page asks, and says why a pin was
// refused. It sends no place and no size: a pinned pane stays where its own tab's layout has it.

import { atoms, pushNotification } from "./global";
import { paneIsPinned } from "./pin-state";
import * as services from "./services";

export { paneIsPinned };

function say(title: string, message: string): void {
    pushNotification({
        icon: "fa-thumbtack",
        title,
        message,
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + 6000,
    });
}

/** Pin the pane `blockId`. Nothing moves. */
export async function pinPane(blockId: string): Promise<void> {
    const ws = atoms.workspace();
    if (!ws || paneIsPinned(blockId)) return;
    try {
        await services.WorkspaceService.PinBlockToWindow(ws.oid, blockId);
    } catch (e) {
        say("Not pinned", String(e instanceof Error ? e.message : e));
    }
}

/** Unpin `blockId`: it is an ordinary pane of the tab that is showing (it moves there when that is not its own tab). */
export async function unpinPane(blockId: string): Promise<void> {
    const ws = atoms.workspace();
    if (!ws || !paneIsPinned(blockId)) return;
    try {
        await services.WorkspaceService.UnpinBlockFromWindow(ws.oid, blockId, atoms.activeTabId() ?? "");
    } catch (e) {
        say("Not unpinned", String(e instanceof Error ? e.message : e));
    }
}

/** Pin the pane if it is not pinned, unpin it if it is. */
export function togglePin(blockId: string): Promise<void> {
    return paneIsPinned(blockId) ? unpinPane(blockId) : pinPane(blockId);
}
