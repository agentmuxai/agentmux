// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Docking what a floating window holds where the window itself was dropped. */

import { redockFloaterPane } from "./floater-panes";

// The landing guides' directions (the layout's DropDirection): even are above and below, odd are left and right.
const RIGHT = 1;
const BOTTOM = 2;
const CENTER = 8;

/** Every pane of the floater goes to the drop: the first where the ghost was, each next one beside the one
 *  before it, along the drop's axis, so they keep their order. Dropped on a pane's middle, all join its tabs. */
export async function dockFloaterPanes(
    panes: Parameters<typeof redockFloaterPane>[0][],
    source: { tabId: string; workspaceId: string },
    target: { tabId: string; workspaceId: string },
    drop: { block_id?: string | null; dir?: number | null }
): Promise<void> {
    const asTab = drop.dir === CENTER && !!drop.block_id;
    const beside = drop.dir != null && drop.dir % 2 === 0 ? BOTTOM : RIGHT;
    let before: string | null = null;
    for (const pane of panes) {
        const ghost =
            asTab || before === null
                ? { blockId: drop.block_id, dir: drop.dir, asTab }
                : { blockId: before, dir: beside, asTab: false };
        await redockFloaterPane(pane, source, target, ghost);
        before = pane.blockId;
    }
}
