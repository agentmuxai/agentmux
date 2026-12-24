// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The last message this window itself sent in each pane, as it sent it, with the row it became. A retry sends
 * these words again as the person's and no others: the conversation's rows only say whether that message is
 * still what started the last turn. Kept while the window runs. After the pane is mounted again its row can
 * carry another id, and a retry then asks the agent to go on.
 */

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

/** `message` is this window's own entry for a message it sent, taken as srv accepts it. */
export function rememberOwnSend(blockId: string, message: Omit<OwnSend, "rowId"> & { id: string }): void {
    const { id, text, attachments, system } = message;
    sent.set(blockId, { rowId: id, text, ...(attachments?.length ? { attachments } : {}), ...(system ? { system: true } : {}) });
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
