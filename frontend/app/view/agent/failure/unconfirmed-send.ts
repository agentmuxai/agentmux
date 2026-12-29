// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A message that srv may or may not have: the connection closed before it said so. Sending it again could deliver it
 * twice, so nothing here does. The person gets the words and the files back in the box, and the row for a message that
 * had no answer. It is not kept with the refused messages (refused-send.ts): a sign-in or a retried turn sends those by
 * itself.
 */

import { snapshot as paneSnapshot } from "@/app/store/agent-pane-state-store";
import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { takeDraftFiles } from "../agent-input-history";
import { restoreToComposer } from "../composer-restore";
import { isFollowed } from "../offline/held-sends";
import { getComposerDraft } from "../reload-persistence";
import { draftAgentOf } from "../shutdown/return-unsent";
import { raiseFailure } from "./failure-writer";
import { answerNoteRefused } from "./refused-answer";
import { oweUnconfirmedDocument } from "./refused-send";
import { isRefusedMessage, NO_ANSWER, refusedMessageFailure } from "./refused-message";

interface Unconfirmed {
    /** The id it was sent with. */
    id: string;
    text: string;
    attachments?: AttachmentRef[];
    /** AgentMux's own message: its words are not the person's to edit and send as theirs. */
    system?: boolean;
    /** The note of an answer or a decline: the tool use id of its question. */
    answerFor?: string;
}

export function giveBackUnconfirmed(pane: { blockId: string; model: Pick<AgentPaneModel, "dispatchPane"> }, message: Unconfirmed): void {
    if (isFollowed(message.id)) return;
    // The row of another failure stays, with the way to its fix.
    const up = paneSnapshot(pane.blockId)?.failure;
    if (!up || isRefusedMessage(up.data)) {
        raiseFailure(pane.model, { source: "command", failure: refusedMessageFailure(NO_ANSWER), at: Date.now(), endsTurn: false });
    }
    // The note of an answer: its question comes back, filled in, and the person decides whether to answer again.
    if (message.answerFor) answerNoteRefused(pane.blockId, message.answerFor);
    else if (message.system) oweUnconfirmedDocument(pane.blockId, message.text, message.attachments ?? []);
    else void putBack(pane.blockId, message);
}

/**
 * A message srv took from its queue and put back in the agent's draft, whose notice the pane did not get. Nothing failed.
 * The box gets the words unless it has them already: it writes over the draft with what it holds.
 */
export function takeReturned(blockId: string, message: Unconfirmed): void {
    if (message.answerFor) answerNoteRefused(blockId, message.answerFor);
    if (message.system || isFollowed(message.id)) return;
    // Whole paragraphs: "no" is not in a box that holds "not yet".
    const there = `\n\n${getComposerDraft(blockId) ?? ""}\n\n`.includes(`\n\n${message.text}\n\n`);
    void putBackReturned(blockId, { ...message, text: there ? "" : message.text });
}

/** srv keeps the files with the draft too: taken from it here, so the box that next opens does not add them again. */
async function putBackReturned(blockId: string, message: Unconfirmed): Promise<void> {
    const agent = message.attachments?.length ? draftAgentOf(blockId) : null;
    const kept = agent ? await takeDraftFiles(agent) : [];
    await putBack(blockId, { ...message, attachments: [...(message.attachments ?? []), ...kept] });
}

/** The files first: words sent before the tray has them would go without them. */
async function putBack(blockId: string, { text, attachments }: Unconfirmed): Promise<void> {
    if (attachments?.length) {
        // Loaded here, as in `shutdown/return-unsent.ts`: the tray brings the app's global store with it.
        const { getAttachmentDraft } = await import("../attachments/attachment-draft");
        const tray = getAttachmentDraft(blockId);
        // Each file once: the agent's draft can name the ones the message has.
        const has = new Set(tray.refs().map((f) => f.id));
        await tray.restoreRefs(attachments.filter((f) => !has.has(f.id) && has.add(f.id)));
    }
    restoreToComposer(blockId, text);
}
