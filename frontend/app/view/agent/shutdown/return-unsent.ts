// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shut down ends the pane with the agent. What the person typed in this window and has not sent (held while the agent
 * worked, or refused while it was signed out) goes into the agent's message box: its unsent draft, which a pane opened
 * on the agent shows. It is taken before the shutdown and written after it, behind what srv adds from its own queue
 * (`sagas/return_typed.rs`), which was typed earlier.
 */

import * as MOS from "@/app/store/mos";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { historyAgentId } from "../agent-input-history";
import { joinDraft, restoreToComposer } from "../composer-restore";
import { forgetRefusedSend, refusedSendOf } from "../failure/refused-send";

/** srv keeps no draft longer than this (`INPUT_HISTORY_MAX_TEXT`, bytes). */
const DRAFT_MAX_BYTES = 64 * 1024;

export interface UnsentMessage {
    text: string;
    attachments?: AttachmentRef[];
}

export interface Unsent {
    agentId: string | null;
    messages: UnsentMessage[];
}

/** What became of typed messages, as srv's quit summary names it. */
export interface ReturnedTyped {
    returned_typed: number;
    unsaved_typed: number;
    returned_files: boolean;
}

const takers = new Map<string, () => UnsentMessage[]>();

/** A pane's way to hand over the messages it holds; returns what unregisters it. */
export function registerUnsentTaker(blockId: string, take: () => UnsentMessage[]): () => void {
    takers.set(blockId, take);
    return () => {
        if (takers.get(blockId) === take) takers.delete(blockId);
    };
}

/** What the pane of `blockId` holds, oldest first; it holds them no more. */
export function takeHeldMessages(blockId: string): UnsentMessage[] {
    return takers.get(blockId)?.() ?? [];
}

export function takeUnsentForShutdown(blockId: string): Unsent {
    const agentId = historyAgentId(MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))()?.meta);
    const refused = refusedSendOf(blockId);
    if (refused) forgetRefusedSend(blockId);
    // AgentMux's own document is not the person's to send again as theirs.
    const messages = [...(refused && !refused.system ? [refused] : []), ...takeHeldMessages(blockId)];
    return { agentId, messages };
}

/** Add them to the agent's draft. Never fails: what can't be saved is counted, for the notice to say. */
export async function saveUnsent({ agentId, messages }: Unsent): Promise<ReturnedTyped> {
    const texts = messages.map((m) => m.text).filter((text) => text.trim());
    const returned_files = messages.some((m) => m.attachments?.length);
    const none = { returned_typed: 0, unsaved_typed: texts.length, returned_files };
    if (!agentId || texts.length === 0) return none;
    try {
        // A draft that can't be read is not written over.
        let draft = (await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId })).text ?? "";
        let saved = 0;
        for (const text of texts) {
            const joined = joinDraft(draft, text);
            if (new TextEncoder().encode(joined).length > DRAFT_MAX_BYTES) continue;
            draft = joined;
            saved++;
        }
        const stored = (await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId, text: draft })).text;
        if (stored !== draft) return none;
        return { returned_typed: saved, unsaved_typed: texts.length - saved, returned_files };
    } catch {
        return none;
    }
}

/** The shutdown did not happen: the pane still has its box, so they go back into it. */
export async function putBackUnsent(blockId: string, { messages }: Unsent): Promise<void> {
    for (const { text, attachments } of messages) {
        if (attachments?.length) {
            // Loaded here: the tray brings the app's global store with it, which nothing else in this module needs.
            const { getAttachmentDraft } = await import("../attachments/attachment-draft");
            await getAttachmentDraft(blockId).restoreRefs(attachments);
        }
        restoreToComposer(blockId, text);
    }
}
