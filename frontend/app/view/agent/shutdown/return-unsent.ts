// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shut down ends the pane with the agent. What the person typed in this window and has not sent (held while the agent
 * worked, or refused while it was signed out) goes into the agent's message box first: its unsent draft, which a pane
 * opened on the agent shows. srv adds to it what it still holds (`sagas/return_typed.rs`).
 */

import * as MOS from "@/app/store/mos";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { agentDraft, historyAgentId } from "../agent-input-history";
import { joinDraft, restoreToComposer } from "../composer-restore";
import { forgetRefusedSend, refusedSendOf } from "../failure/refused-send";

const takers = new Map<string, () => string[]>();

/** A pane's way to hand over the messages it holds; returns what unregisters it. */
export function registerUnsentTaker(blockId: string, take: () => string[]): () => void {
    takers.set(blockId, take);
    return () => {
        if (takers.get(blockId) === take) takers.delete(blockId);
    };
}

/** What the pane of `blockId` holds, oldest first; it holds them no more. */
export function takeUnsent(blockId: string): string[] {
    return takers.get(blockId)?.() ?? [];
}

/** Returns how many messages went into the box. Fails, with the messages back in the pane's box, when it can't be written. */
export async function returnUnsentBeforeShutdown(blockId: string): Promise<number> {
    const agentId = historyAgentId(MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))()?.meta);
    if (!agentId) return 0;
    const refused = refusedSendOf(blockId);
    // AgentMux's own document is not the person's to send again as theirs.
    const unsent = [...(refused && !refused.system ? [refused.text] : []), ...takeUnsent(blockId)];
    if (refused) forgetRefusedSend(blockId);
    if (unsent.length === 0) return 0;
    try {
        const text = unsent.reduce(joinDraft, (await agentDraft(agentId)) ?? "");
        await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId, text });
    } catch (e) {
        unsent.forEach((message) => restoreToComposer(blockId, message));
        throw e;
    }
    return unsent.length;
}
