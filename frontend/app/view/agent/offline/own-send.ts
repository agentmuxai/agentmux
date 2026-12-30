// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The last message this window itself sent in each pane, as it sent it, with the row it became. A retry sends
 * these words again as the person's and no others: the conversation's rows only say whether that message is
 * still what started the last turn. Kept while the window runs. After the pane is mounted again its row can
 * carry another id, and a retry then asks the agent to go on.
 */

import { addWSReconnectHandler } from "@/app/store/ws";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";

export interface OwnSend {
    /** The row the message became. */
    rowId: string;
    text: string;
    attachments?: AttachmentRef[];
    /** AgentMux's own message (the start-up document), sent by the pane: a resend keeps that. */
    system?: boolean;
}

const sent = new Map<string, OwnSend>();
/** The id srv knows each pane's last own message by. */
const srvIds = new Map<string, string>();
/** The panes whose last own message srv accepted, could not start, and holds. */
const heldBySrv = new Set<string>();
let watchingReconnects = false;
/** How often the connection to srv came back: each time, srv may have restarted and lost what it held. */
let reconnects = 0;

/** `message` is this window's own entry for a message it sent, taken as srv accepts it. */
export function rememberOwnSend(blockId: string, message: Omit<OwnSend, "rowId"> & { id: string }): void {
    const { id, text, attachments, system } = message;
    sent.set(blockId, { rowId: id, text, ...(attachments?.length ? { attachments } : {}), ...(system ? { system: true } : {}) });
    srvIds.set(blockId, id);
    heldBySrv.delete(blockId);
}

/** srv says it holds the message `messageId`, already accepted: it runs it itself, once it can. */
export function noteSrvHolds(blockId: string, messageId: string): void {
    if (srvIds.get(blockId) !== messageId) return;
    if (!watchingReconnects) {
        watchingReconnects = true;
        // srv may have restarted and lost what it held: believe none of it, so that a retry sends again.
        addWSReconnectHandler(() => {
            reconnects++;
            heldBySrv.clear();
        });
    }
    heldBySrv.add(blockId);
}

/** srv is running `messageId`: it no longer holds it. */
export function noteSrvRuns(blockId: string, messageId: string): void {
    if (srvIds.get(blockId) === messageId) heldBySrv.delete(blockId);
}

/**
 * Asked before the pane restarts the agent: whether srv holds the pane's last own message, as far as it was told. The
 * restarted agent runs what srv holds and says it accepted it while the restart is still being answered, so asking
 * afterwards is too late. The answer turns to no if srv may have restarted meanwhile.
 */
export function srvHoldBeforeRestart(blockId: string): () => boolean {
    const held = heldBySrv.has(blockId);
    const before = reconnects;
    return () => held && reconnects === before;
}

export function forgetSrvHold(blockId: string): void {
    heldBySrv.delete(blockId);
}

export function ownSendOf(blockId: string): OwnSend | undefined {
    return sent.get(blockId);
}

/** The row took the id its transcript record gives it, when `done`; `done` is handed back. */
export function renameOwnSend(blockId: string, from: string, to: string, done = true): boolean {
    const own = sent.get(blockId);
    if (done && own?.rowId === from) sent.set(blockId, { ...own, rowId: to });
    return done;
}

/** The sends srv has not answered, by message id, each with whether srv has said since that it has the message. Kept
 *  here, since the pane may be built anew meanwhile and then lists nothing. */
const underWay = new Map<string, boolean>();
let started = 0;

export function sendStarts(messageId: string): void {
    underWay.set(messageId, false);
    started++;
}

/** How many sends have started in this window, for a caller that asks whether one did since it last looked. */
export function sendsStarted(): number {
    return started;
}

/** srv says that it queued `messageId`, or that the agent has it. */
export function noteSrvHas(messageId: string): void {
    if (underWay.has(messageId)) underWay.set(messageId, true);
}

/** The send has ended, answered or not: whether srv had said by then that it has the message. */
export function sendEnds(messageId: string): boolean {
    const has = underWay.get(messageId) === true;
    underWay.delete(messageId);
    return has;
}
