// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shut down ends the pane with the agent. What the person typed in this window and has not sent (held while the agent
 * worked, or refused while it was signed out) goes into the agent's message box: its unsent draft, which a pane opened
 * on the agent shows. It is taken before the shutdown and written after it, behind what srv adds from its own queue
 * (`sagas/return_typed.rs`), which was typed earlier. The files of a message go with the draft, and come back to the
 * tray of the composer that next opens on the agent.
 */

import { isConnectionLost } from "@/app/store/connection-lost";
import * as MOS from "@/app/store/mos";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { addDraftFiles, flushAgentDraft, historyAgentId, inDraftTurn, keepDraftFiles, takeDraftFiles } from "../agent-input-history";
import { composerDraftRead, composerHoldsItsOwn, holdsWords, joinDraft, restoreToComposer } from "../composer-restore";
import { forgetRefusedSend, refusedSendOf } from "../failure/refused-send";
import { getComposerDraft, readSession, setComposerDraft, writeSession } from "../reload-persistence";
import { putInBox } from "../returned-words";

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

/** A message on its way into the draft of an agent that is out of its pane, kept in the window until srv has it. */
export interface OwedDraft {
    id: string;
    /** The pane it was typed in. */
    blockId: string;
    agentId: string;
    text: string;
    attachments?: AttachmentRef[];
    /** The words have been sent to be written: srv may have them. */
    writing?: boolean;
    /** When srv stored the draft with them in it, in Unix ms. */
    savedAt?: number;
}

const OWED_KEY = "agentmux:owed-drafts";
const allOwed = () => readSession<OwedDraft[]>(OWED_KEY) ?? [];

function keepOwed(owed: OwedDraft): void {
    const all = allOwed();
    const at = all.findIndex((o) => o.id === owed.id);
    if (at < 0) all.push(owed);
    else all[at] = owed;
    writeSession(OWED_KEY, all);
}

/**
 * Keep `message` for the agent's draft, before anything is waited for: the connection may be down, and the page reloaded
 * before it is back. Nothing when there is no draft to owe it to.
 */
export function owe(blockId: string, agentId: string | null, { text, attachments }: UnsentMessage): OwedDraft | undefined {
    if (!agentId || (!text.trim() && !attachments?.length)) return undefined;
    const owed = { id: crypto.randomUUID(), blockId, agentId, text, ...(attachments?.length ? { attachments } : {}) };
    keepOwed(owed);
    return owed;
}

/** It went to the agent, or somewhere else has it now. */
export function forgetOwed(owed: OwedDraft | undefined): void {
    if (!owed) return;
    const rest = allOwed().filter((o) => o.id !== owed.id);
    writeSession(OWED_KEY, rest.length > 0 ? rest : undefined);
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

/**
 * Add them to the agent's draft. What can't be saved is counted, for the notice to say. Never fails, but for an `owed`
 * message whose call the connection took: that one is to be asked again (`saveOwed`).
 */
export async function saveUnsent({ agentId, messages }: Unsent, owed?: OwedDraft): Promise<ReturnedTyped & { kept_files: boolean }> {
    const typed = messages.filter((m) => m.text.trim());
    const all = messages.flatMap((m) => m.attachments ?? []);
    const none = { returned_typed: 0, unsaved_typed: typed.length, returned_files: all.length > 0, kept_files: false };
    if (!agentId || (typed.length === 0 && all.length === 0)) return none;
    const saved = typed.length > 0 ? await saveTexts(agentId, typed, owed) : [];
    if (!saved) return none;
    // A message whose words did not fit keeps its files out too: they would arrive without it.
    const files = messages.filter((m) => !m.text.trim() || saved.includes(m)).flatMap((m) => m.attachments ?? []);
    const add = async () => {
        if (!owed) return keepDraftFiles(agentId, files);
        return addDraftFiles(agentId, files).catch((e) => {
            if (isConnectionLost(e)) throw e;
            return false;
        });
    };
    const kept = files.length > 0 && (await add());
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

/** `saveUnsent` for an owed message: asked again for as long as the connection takes the question. */
export async function saveOwed(owed: OwedDraft): ReturnType<typeof saveUnsent> {
    const { agentId, text, attachments } = owed;
    for (;;) {
        try {
            const saved = await saveUnsent({ agentId, messages: [{ text, attachments }] }, owed);
            forgetOwed(owed);
            return saved;
        } catch (e) {
            if (!isConnectionLost(e)) throw e;
        }
    }
}

/**
 * For a new page: what the last one had not got into a draft yet. Resolves once srv has answered for all of it; the app
 * waits for that before it draws the panes, whose boxes read the drafts.
 */
export async function handOverOwedDrafts(): Promise<void> {
    for (const owed of allOwed()) {
        const saved = await saveOwed(owed);
        if (saved.returned_typed > 0 || saved.kept_files) await intoBoxAfterReload(owed);
        const text = saved.unsaved_typed > 0 ? owed.text : "";
        const attachments = saved.returned_files ? owed.attachments : undefined;
        // srv keeps nothing for it: into the box of the pane it was typed in, so it is not lost.
        if (text || attachments) await putBackUnsent(owed.blockId, { agentId: owed.agentId, messages: [{ text, attachments }] });
    }
}

/**
 * For a new page, once srv has `owed` in the draft. A box that will read the draft finds it there. One with a stored
 * draft of its own would hide it, and one that opened meanwhile has read the draft already: those are given it.
 */
async function intoBoxAfterReload({ blockId, agentId, text, attachments, savedAt }: OwedDraft): Promise<void> {
    // A box that is opening may read these words from the draft just now.
    await composerDraftRead(blockId);
    if (!composerHoldsItsOwn(blockId)) return;
    const block = await MOS.reloadMuxObject<Block>(MOS.makeORef("block", blockId)).catch(() => null);
    if (!block) return;
    const now = block.meta?.["agentId"];
    // No agent in the pane: the words go behind its stored draft, and the files stay with the agent's.
    if (!now) return behindOwnDraft(blockId, agentId, now, text);
    if (historyAgentId({ agentId: now }) !== agentId) return;
    const messages = [{ text, files: attachments ?? [], held: false }];
    await putInBox(blockId, { from_block: blockId, to_block: blockId, agent_id: agentId, messages, in_draft: true, draft_saved_at: savedAt });
}

/**
 * The pane's own draft is read before the agent's: what is typed there would hide `text`, so it goes behind that too.
 * Not when another agent has the pane (`now`) by then: what is in its box is that one's.
 */
function behindOwnDraft(blockId: string, agentId: string | null, now: unknown, text: string): void {
    if (now && (agentId === null || historyAgentId({ agentId: now }) !== agentId)) return;
    const typed = getComposerDraft(blockId);
    if (typed) setComposerDraft(blockId, joinDraft(typed, text));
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
    const owed = owe(blockId, agentId, message);
    if (agentId) await flushAgentDraft(agentId);
    const saved = owed ? await saveOwed(owed) : await saveUnsent({ agentId, messages: [message] });
    const words = saved.unsaved_typed > 0 ? message.text : "";
    const files = saved.returned_files ? message.attachments : undefined;
    if (words || files) return putBackUnsent(blockId, { agentId, messages: [{ text: words, attachments: files }] });
    behindOwnDraft(blockId, agentId, paneAgent(blockId), message.text);
}

/** The messages whose words are now in the agent's draft; nothing when the draft could not be written. */
const saveTexts = (agentId: string, messages: UnsentMessage[], owed?: OwedDraft) =>
    inDraftTurn(agentId, () => writeTexts(agentId, messages, owed));

async function writeTexts(agentId: string, messages: UnsentMessage[], owed?: OwedDraft): Promise<UnsentMessage[] | undefined> {
    try {
        // A draft that can't be read is not written over.
        let draft = (await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId })).text ?? "";
        const saved: UnsentMessage[] = [];
        for (const message of messages) {
            // Written before, and only the answer was lost: not a second time.
            if (owed?.writing && holdsWords(draft, message.text)) {
                saved.push(message);
                continue;
            }
            const joined = joinDraft(draft, message.text);
            if (new TextEncoder().encode(joined).length > DRAFT_MAX_BYTES) continue;
            draft = joined;
            saved.push(message);
        }
        if (owed) keepOwed(Object.assign(owed, { writing: true }));
        const { text: stored, saved_at } = await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId, text: draft });
        if (owed) owed.savedAt = saved_at;
        return stored === draft ? saved : undefined;
    } catch (e) {
        if (owed && isConnectionLost(e)) throw e;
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
        void getAttachmentDraft(blockId).restoreRefs([...files.values()]);
    }
    for (const { text } of messages) restoreToComposer(blockId, text);
}
