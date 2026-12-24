// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The messages a pane holds while its agent works, kept by srv for the agent (`agent.held-messages`) so a reload of
 * the window, an update or a restart doesn't lose them. srv drops a message's row when it takes the message
 * (`agentinput` with its id); the pane drops it when the message leaves the queue another way (ArrowUp, a rejection).
 * Every call is best effort: a message srv can't keep is still held in the pane as before.
 *
 * A message kept for more than an hour doesn't send itself: it goes back into an empty composer, or waits as a row
 * the person sends or removes, outside the held queue.
 */

import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { getBlockMetaKeyAtom } from "@/app/store/block-atom-cache";
import { snapshot as paneSnapshot } from "@/app/store/agent-pane-state-store";
import type { PaneFailure } from "@/app/store/agent-pane-state/types";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { BlockService } from "@/app/store/services";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import type { HeldMessageEntry } from "@/types/rpc/HeldMessageEntry";
import { agentDraft, saveAgentDraft } from "../agent-input-history";
import { getAttachmentDraft } from "../attachments/attachment-draft";
import { restoreToComposer } from "../composer-restore";
import { getComposerDraft } from "../reload-persistence";

/** A message typed while the agent was busy (or an idle send waiting on a deferred refresh), until it is delivered. */
export interface HeldMessage {
    id: string;
    text: string;
    authWasKnownBadAtQueueTime: boolean;
    /**
     * A live "auth" failure the caller captured before its TurnStart
     * cleared `state.failure` (idle-send hold only).
     * authWasKnownBadAtQueueTime can't carry it: a mid-turn 401/403
     * never sets canRetry/loginWaiting. Without it, an item whose
     * deferred refresh then FAILS is delivered to the bad credential.
     * Re-dispatched on rejection so the login banner returns (#2338).
     */
    authFailureToPreserve: PaneFailure | null;
    /**
     * True only for the idle-send hold, whose caller (handleSendMessage)
     * already dispatched an optimistic TurnStart; the busy-path hold
     * never did. On rejection this says whether to roll that TurnStart
     * back, or the pane stays "Working…" forever (#2338).
     */
    initiatedTurnOptimistically: boolean;
    /** The agent srv keeps it for; absent when it isn't kept (AgentMux's own message, a pane with no agent). */
    keptFor?: string;
}

/** The parts of the pane's command state the held queue needs. */
export interface HeldState {
    heldQueue: HeldMessage[];
    attachmentsByMessage: Map<string, AttachmentRef[]>;
    systemMessages: Set<string>;
    resendMessages: Set<string>;
    /** Messages kept from long ago, shown for the person to send or remove: never in `heldQueue`. */
    oldHeld: Map<string, HeldMessage>;
    isDisposed: boolean;
    /** The agent whose kept messages this pane has brought back. */
    restoredFor?: string;
}

export interface HeldPane {
    blockId: string;
    model: AgentPaneModel;
    block: () => { meta?: Record<string, any> } | undefined;
    canRetry: () => boolean;
    loginWaiting: () => boolean;
}

const agentOf = (pane: HeldPane): string | undefined => pane.block()?.meta?.["agentId"] || undefined;

/** srv's refusal of a message that was taken back, in this page or another. */
export const isTakenBackError = (error: string): boolean => error.includes("message taken back");

/** `blockId`: the pane holding it, which alone brings it back while that pane exists. */
export async function keepHeld(agentId: string, blockId: string, entry: HeldMessageEntry): Promise<void> {
    try {
        await RpcApi.AgentHeldMessagesCommand(TabRpcClient, { agent_id: agentId, blockid: blockId, add: entry });
    } catch {
        // Not kept: the pane still holds it.
    }
}

export async function dropHeld(agentId: string, messageId: string): Promise<void> {
    try {
        await RpcApi.AgentHeldMessagesCommand(TabRpcClient, { agent_id: agentId, remove: messageId });
    } catch {
        // srv drops it itself when it takes the message.
    }
}

/** A kept copy of srv's, by the agent it is for and its message id. */
export interface KeptCopy {
    agentId: string;
    messageId: string;
}

/** The person has these messages again, or sent them again: srv's copies go. */
export function dropCopies(copies: KeptCopy[] | undefined): void {
    for (const c of copies ?? []) void dropHeld(c.agentId, c.messageId);
}

/** Show message `id` as one that couldn't be sent: Send and Remove, and nothing sends it by itself. With no row for it
 *  here (accepted already, or refused and behind the failure row), its text comes from srv's copy for `agentId`. */
export function showUnsent(blockId: string, model: Pick<AgentPaneModel, "dispatchPane">, id: string, agentId?: string): void {
    const rowHere = () => paneSnapshot(blockId)?.pending.find((m) => m.id === id);
    const row = rowHere();
    if (!row) {
        const asked = agentId ? keptHeld(agentId, blockId).then((kept) => kept.find((k) => k.message_id === id)) : askKept(blockId, id);
        void asked?.then((k) => {
            if (!k?.unsent || rowHere()) return;
            const attachments = k.attachments?.length ? { attachments: k.attachments } : {};
            model.dispatchPane({ type: "PendingMessageQueued", id, text: k.text, at: Date.now(), enqueuedWhileBusy: true, ...attachments, ...(k.resend ? { resend: true } : {}), old: true, unsent: true }, "system");
        });
        return;
    }
    if (row.old) return;
    model.dispatchPane({ type: "PendingMessageRejected", id }, "system");
    model.dispatchPane(
        {
            type: "PendingMessageQueued",
            id,
            text: row.text,
            at: row.createdAt,
            enqueuedWhileBusy: true,
            ...(row.attachments?.length ? { attachments: row.attachments } : {}),
            ...(row.resend ? { resend: true } : {}),
            old: true,
            unsent: true,
        },
        "system",
    );
}

/** The old row `id` and what sending it takes: one restored from srv's copy, or one this page saw given up. */
function oldRow(pane: HeldPane, s: HeldState, id: string): HeldMessage | undefined {
    const restored = s.oldHeld.get(id);
    if (restored) return restored;
    const row = paneSnapshot(pane.blockId)?.pending.find((m) => m.id === id && m.old);
    const agentId = agentOf(pane);
    if (!row || !agentId) return undefined;
    if (row.attachments?.length) s.attachmentsByMessage.set(id, row.attachments as AttachmentRef[]);
    if (row.resend) s.resendMessages.add(id);
    return heldFrom({ message_id: id, text: row.text, attachments: [], resend: !!row.resend }, agentId);
}

/** Removes a message's kept copy for this window to use: false when another had it already, so it is not this one's. */
async function takeHeld(agentId: string, messageId: string): Promise<boolean> {
    try {
        return (await RpcApi.AgentHeldMessagesCommand(TabRpcClient, { agent_id: agentId, remove: messageId })).removed;
    } catch {
        // srv didn't answer: the copy may still be there, so the text is shown rather than lost.
        return true;
    }
}

/** What srv still keeps under the pane's message `messageId`, which means the agent hasn't got it: undefined when
 *  nothing. Null, with nothing asked, when the pane has no agent. */
export function askKept(blockId: string, messageId: string): Promise<HeldMessageEntry | undefined> | null {
    const agentId = getBlockMetaKeyAtom(blockId, "agentId")() as string | undefined;
    if (!agentId) return null;
    return keptHeld(agentId, blockId).then((kept) => kept.find((k) => k.message_id === messageId));
}

/** The agent's held messages, oldest first, each saying whether srv has it queued behind `blockId`'s running turn. */
async function keptHeld(agentId: string, blockId: string): Promise<HeldMessageEntry[]> {
    try {
        return (await RpcApi.AgentHeldMessagesCommand(TabRpcClient, { agent_id: agentId, blockid: blockId })).messages;
    } catch {
        return [];
    }
}

/** Put a message on the held queue, and have srv keep the person's own. */
export function hold(pane: HeldPane, s: HeldState, item: HeldMessage): void {
    const agentId = s.systemMessages.has(item.id) ? undefined : agentOf(pane);
    s.heldQueue.push({ ...item, keptFor: agentId });
    if (!agentId) return;
    const attachments = s.attachmentsByMessage.get(item.id) ?? [];
    void keepHeld(agentId, pane.blockId, { message_id: item.id, text: item.text, attachments, resend: s.resendMessages.has(item.id) });
}

/** Bring back what srv kept of the pane's agent: queued as before, or sent at once (`flush`) when no turn is running.
 *  One srv already holds behind the running turn comes back as waiting: srv delivers it, ArrowUp takes it back. */
export async function restoreHeld(pane: HeldPane, s: HeldState, flush: () => Promise<void>): Promise<void> {
    const agentId = agentOf(pane);
    if (!agentId || s.restoredFor === agentId) return;
    s.restoredFor = agentId;
    const kept = await keptHeld(agentId, pane.blockId);
    if (s.isDisposed || agentOf(pane) !== agentId) return;
    const here = new Set([...s.heldQueue, ...(paneSnapshot(pane.blockId)?.pending ?? [])].map((m) => m.id));
    let back = kept.filter((k) => !here.has(k.message_id));
    // One that couldn't be sent waits for the person, as a row of its own.
    for (const k of back.filter((k) => k.unsent)) {
        showKept(pane, s, k, true);
        s.oldHeld.set(k.message_id, heldFrom(k, agentId));
    }
    back = back.filter((k) => !k.unsent);
    // One srv holds behind a running turn is delivered by srv, however long it has waited.
    const old = back.filter((k) => k.waiting_ahead === undefined && Date.now() - (k.queued_at_ms ?? Date.now()) > OLD_AFTER_MS);
    if (old.length > 0) {
        back = back.filter((k) => !old.includes(k));
        const inComposer = await intoEmptyComposer(pane, agentId, old);
        if (s.isDisposed || agentOf(pane) !== agentId) return;
        if (!inComposer) {
            for (const k of old) {
                showKept(pane, s, k, true);
                s.oldHeld.set(k.message_id, heldFrom(k, agentId));
            }
        }
    }
    if (back.length === 0) return;
    for (const k of back) {
        showKept(pane, s, k, false);
        if (k.waiting_ahead !== undefined) {
            pane.model.dispatchPane({ type: "PendingMessageFlushStarted", id: k.message_id }, "system");
            pane.model.dispatchPane({ type: "PendingMessageWaiting", id: k.message_id, ahead: k.waiting_ahead }, "system");
        }
    }
    const held = back.filter((k) => k.waiting_ahead === undefined);
    // Ahead of anything typed since the reload: these are older.
    s.heldQueue.unshift(...held.map((k) => heldFrom(k, agentId)));
    if (held.length === 0) return;
    await flushIfIdle(pane, flush);
}

/** How long a kept message may still send itself. */
const OLD_AFTER_MS = 60 * 60 * 1000;

const heldFrom = (k: HeldMessageEntry, agentId: string): HeldMessage => ({
    id: k.message_id,
    text: k.text,
    authWasKnownBadAtQueueTime: false,
    authFailureToPreserve: null,
    initiatedTurnOptimistically: false,
    keptFor: agentId,
});

/** A kept message's row in the pane. */
function showKept(pane: HeldPane, s: HeldState, k: HeldMessageEntry, old: boolean): void {
    const attachments = k.attachments ?? [];
    if (attachments.length > 0) s.attachmentsByMessage.set(k.message_id, attachments);
    if (k.resend) s.resendMessages.add(k.message_id);
    pane.model.dispatchPane(
        {
            type: "PendingMessageQueued",
            id: k.message_id,
            text: k.text,
            at: Date.now(),
            enqueuedWhileBusy: true,
            ...(attachments.length > 0 ? { attachments } : {}),
            ...(k.resend ? { resend: true } : {}),
            ...(old ? { old: true } : {}),
            ...(k.unsent ? { unsent: true } : {}),
        },
        "system",
    );
}

/** Puts old messages back into the composer, in order, when nothing is in it: nothing typed, saved or attached.
 *  False when something is. Another window showing this agent may be doing the same: each message goes to the one
 *  whose removal took it. */
async function intoEmptyComposer(pane: HeldPane, agentId: string, old: HeldMessageEntry[]): Promise<boolean> {
    const tray = getAttachmentDraft(pane.blockId);
    const busy = () => !!getComposerDraft(pane.blockId)?.trim() || !tray.isEmpty();
    // The agent's saved draft reaches the composer a moment after the pane opens: it counts as something in it.
    if (busy() || (await agentDraft(agentId))?.trim() || busy()) return false;
    const taken = await Promise.all(old.map((k) => takeHeld(agentId, k.message_id)));
    const mine = old.filter((_, i) => taken[i]);
    const text = mine.map((k) => k.text).filter(Boolean).join("\n\n");
    // Typed while the copies were removed: the restored text is added below it, and the composer saves the whole.
    const empty = !busy();
    restoreToComposer(pane.blockId, text);
    if (text && empty) saveAgentDraft(agentId, text);
    const attachments = mine.flatMap((k) => k.attachments ?? []);
    if (attachments.length > 0) void tray.restoreRefs(attachments);
    return true;
}

/** How long, in half seconds, a pane that just opened waits for its controller. */
const CONTROLLER_TRIES = 20;

/** The pane's controller status. Just after a restart there is no controller yet, and srv answers with the pane's id
 *  and nothing else: a send then is refused and takes the message out of the queue, so it is waited for. */
async function controllerStatus(blockId: string) {
    const read = () => BlockService.GetControllerStatus(blockId).catch(() => null);
    let status = await read();
    for (let tries = 0; status?.blockid && !status.shellprocstatus && tries < CONTROLLER_TRIES; tries++) {
        await new Promise((resolve) => setTimeout(resolve, 500));
        status = await read();
    }
    return status;
}

/** Mid-turn held messages wait for the next tool call. With no turn running nothing else would send them. */
async function flushIfIdle(pane: HeldPane, flush: () => Promise<void>): Promise<void> {
    const status = await controllerStatus(pane.blockId);
    if (status && !status.turn_active && !pane.canRetry() && !pane.loginWaiting()) await flush();
}

/** The person's Send on an old row: it joins the held queue like a message typed now. */
export async function sendOld(pane: HeldPane, s: HeldState, id: string, flush: () => Promise<void>): Promise<void> {
    const item = oldRow(pane, s, id);
    if (!item) return;
    s.oldHeld.delete(id);
    const attachments = s.attachmentsByMessage.get(id) ?? [];
    const resend = s.resendMessages.has(id);
    pane.model.dispatchPane({ type: "PendingMessageRejected", id }, "system");
    showKept(pane, s, { message_id: id, text: item.text, attachments, resend }, false);
    s.heldQueue.push(item);
    // Sent now: a reload before it is delivered brings it back as a recent one.
    if (item.keptFor) void keepHeld(item.keptFor, pane.blockId, { message_id: id, text: item.text, attachments, resend });
    await flushIfIdle(pane, flush);
}

/** The person's Remove on an old row. */
export async function removeOld(pane: HeldPane, s: HeldState, id: string): Promise<void> {
    const item = oldRow(pane, s, id);
    if (!item) return;
    s.oldHeld.delete(id);
    s.attachmentsByMessage.delete(id);
    s.resendMessages.delete(id);
    pane.model.dispatchPane({ type: "PendingMessageRejected", id }, "system");
    if (item.keptFor) await dropHeld(item.keptFor, id);
}
