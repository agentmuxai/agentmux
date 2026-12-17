// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the window knows about the targets of a row's durable action (notification/durable-action.ts). A pane is there while a
 * tab of this window holds its block; an agent while it is on the roster. Where the window cannot tell (a tab whose object has
 * not loaded yet, or no workspace) the answer is "there", so the button shows and the reveal says so (`tellRevealFailure`)
 * when the pane is gone: a button that is missing for a pane that exists is worse than one that reports a pane that does not.
 *
 * The reads are reactive (the workspace and the tab objects are atoms, the roster is a signal), so a row's button follows its
 * target while the panel is open.
 */
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { workspace } from "@/app/store/global";
import * as MOS from "@/store/mos";
import type { TargetLookup } from "@/app/notification/durable-action";

/** Whether a tab of this window holds `blockId`, or this window cannot tell yet. */
export function paneExistsIn(blockId: string, tabIds: string[], tabBlocks: (tabId: string) => string[] | undefined): boolean {
    let unknown = false;
    for (const tabId of tabIds) {
        const blocks = tabBlocks(tabId);
        if (blocks === undefined) unknown = true;
        else if (blocks.includes(blockId)) return true;
    }
    return unknown;
}

export const liveTargets: TargetLookup = {
    paneExists: (blockId) => {
        const ws = workspace();
        if (!ws) return true;
        const tabIds = [...(ws.pinnedtabids ?? []), ...(ws.tabids ?? [])];
        return paneExistsIn(blockId, tabIds, (tabId) => {
            const tab = MOS.getMuxObjectAtom<Tab>(MOS.makeORef("tab", tabId))();
            return tab ? (tab.blockids ?? []) : undefined;
        });
    },
    agentExists: (agentId) => sharedAgentRuntime().rows().some((r) => r.agent_id === agentId),
};
