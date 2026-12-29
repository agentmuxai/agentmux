// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shut down ends the pane with the agent. What the person typed in this window and has not sent (held while the agent
 * worked, or refused while it was signed out) goes into the agent's message box: its unsent draft, which a pane opened
 * on the agent shows. It is taken before the shutdown and written after it, behind what srv adds from its own queue
 * (`sagas/return_typed.rs`), which was typed earlier. The files of a message go with the draft, and come back to the
 * tray of the composer that next opens on the agent.
 */

import * as MOS from "@/app/store/mos";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { flushAgentDraft, historyAgentId, keepDraftFiles, takeDraftFiles } from "../agent-input-history";
import { joinDraft, restoreToComposer } from "../composer-restore";
import { forgetRefusedSend, refusedSendOf } from "../failure/refused-send";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";

/** srv keeps no draft longer than this (`INPUT_HISTORY_MAX_TEXT`, bytes). */
const DRAFT_MAX_BYTES = 64 * 1024;

export interface UnsentMessage {
    text: string;
    attachments?: AttachmentRef[];
    /** The agent whose draft holds the attachments too. */
    draftOf?: string;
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
    const agentId = draftAgentOf(blockId);
    const refused = refusedSendOf(blockId);
    if (refused) forgetRefusedSend(blockId);
    // AgentMux's own document is not the person's to send again as theirs.
    const messages = [...(refused && !refused.system ? [refused] : []), ...takeHeldMessages(blockId)];
    return { agentId, messages };
}

/** Add them to the agent's draft. Never fails: what can't be saved is counted, for the notice to say. */
export async function saveUnsent({ agentId, messages }: Unsent): Promise<ReturnedTyped & { kept_files: boolean }> {
    const typed = messages.filter((m) => m.text.trim());
    const all = messages.flatMap((m) => m.attachments ?? []);
    const none = { returned_typed: 0, unsaved_typed: typed.length, returned_files: all.length > 0, kept_files: false };
    if (!agentId || (typed.length === 0 && all.length === 0)) return none;
    const saved = typed.length > 0 ? await saveTexts(agentId, typed) : [];
    if (!saved) return none;
    // A message whose words did not fit keeps its files out too: they would arrive without it.
    const files = messages.filter((m) => !m.text.trim() || saved.includes(m)).flatMap((m) => m.attachments ?? []);
    const kept = files.length > 0 && (await keepDraftFiles(agentId, files));
    return {
        returned_typed: saved.length,
        unsaved_typed: typed.length - saved.length,
        returned_files: all.length > 0 && !(kept && files.length === all.length),
        kept_files: kept,
    };
}

function paneAgent(blockId: string): unknown {
    return MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))()?.meta?.["agentId"];
}

/** The agent in the pane of `blockId` that has a draft. */
export function draftAgentOf(blockId: string): string | null {
    return historyAgentId(MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))()?.meta);
}

/**
 * The person's `message`, never sent, once its agent is out of the pane of `blockId` (Back to My Agents): it goes into
 * that agent's draft. With no draft to put it in, or when srv does not take it, it stays in the pane's own box.
 */
export async function keepForLeftAgent(blockId: string, agentId: string | null, message: UnsentMessage): Promise<void> {
    if (agentId) await flushAgentDraft(agentId);
    const saved = await saveUnsent({ agentId, messages: [message] });
    const words = saved.unsaved_typed > 0 ? message.text : "";
    const files = saved.returned_files ? message.attachments : undefined;
    if (words || files) return putBackUnsent(blockId, { agentId, messages: [{ text: words, attachments: files }] });
    // Another agent may have the pane by now: what is in its box is that one's.
    const now = paneAgent(blockId);
    if (now && (agentId === null || historyAgentId({ agentId: now }) !== agentId)) return;
    // The pane's own draft is read before the agent's: words still typed there would hide this one.
    const typed = getComposerDraft(blockId);
    if (typed) setComposerDraft(blockId, joinDraft(typed, message.text));
}

/** The messages whose words are now in the agent's draft; nothing when the draft could not be written. */
async function saveTexts(agentId: string, messages: UnsentMessage[]): Promise<UnsentMessage[] | undefined> {
    try {
        // A draft that can't be read is not written over.
        let draft = (await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId })).text ?? "";
        const saved: UnsentMessage[] = [];
        for (const message of messages) {
            const joined = joinDraft(draft, message.text);
            if (new TextEncoder().encode(joined).length > DRAFT_MAX_BYTES) continue;
            draft = joined;
            saved.push(message);
        }
        const stored = (await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId, text: draft })).text;
        return stored === draft ? saved : undefined;
    } catch {
        return undefined;
    }
}

/**
 * The shutdown did not happen: the pane still has its box, so they go back into it. What the draft took comes out again,
 * with anything else it holds: the tray has them from here, each file once however many messages had it.
 */
export async function putBackUnsent(blockId: string, { messages }: Unsent): Promise<void> {
    const files = new Map<string, AttachmentRef>();
    const add = (more: AttachmentRef[]) => {
        for (const file of more) if (!files.has(file.id)) files.set(file.id, file);
    };
    for (const { attachments } of messages) add(attachments ?? []);
    for (const agentId of new Set(messages.map((m) => m.draftOf))) if (agentId) add(await takeDraftFiles(agentId));
    if (files.size > 0) {
        // Loaded here: the tray brings the app's global store with it, which nothing else in this module needs.
        const { getAttachmentDraft } = await import("../attachments/attachment-draft");
        await getAttachmentDraft(blockId).restoreRefs([...files.values()]);
    }
    for (const { text } of messages) restoreToComposer(blockId, text);
}
