// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent leaves a pane (Move here, or the pane was closed and the agent came to another one) while messages the person
 * typed there still wait in srv. srv puts them in the agent's draft and says so (`agent-words-returned`). A message box
 * reads that draft only when it opens, and writes over it with what it holds, so an open one is given the words here,
 * behind what the person is typing. The pane they waited in stops listing them.
 */

import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import * as MOS from "@/app/store/mos";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import type { WordsReturnedEvent } from "@/types/rpc/WordsReturnedEvent";
import { takeDraftFiles } from "./agent-input-history";
import { composerDraftRead, composerHoldsItsOwn, returnToComposer } from "./composer-restore";

export { heldSend } from "./offline/held-sends";

/** Messages that went with the agent before srv had answered their send. */
const returnedUnanswered = new Set<string>();

/** The send of `messageId` has ended, answered or not: whether the message had gone with the agent by then. */
export function wentWithAgent(messageId: string): boolean {
    return returnedUnanswered.delete(messageId);
}

/** Watch for messages that come to, or leave, the pane of `blockId`; returns what stops it. */
export function registerReturnedWords(blockId: string, model: Pick<AgentPaneModel, "state" | "dispatchPane">): () => void {
    // One after another: files take time, and what came first stays first.
    let last = Promise.resolve();
    const stop = onMuxEvent(
        WpsEvent.AgentWordsReturned,
        (data) => {
            if (data.from_block === blockId) unlist(model, data);
            if (data.to_block === blockId) last = last.then(() => putInBox(blockId, data)).catch((e) => console.warn("[returned-words] not all of them are in the box", e));
        },
        MOS.makeORef("block", blockId)
    );
    return () => stop?.();
}

/** The rows of the messages srv had, or is being sent just now: not those this window still holds, which it sends or keeps itself. */
function unlist(model: Pick<AgentPaneModel, "state" | "dispatchPane">, { messages }: WordsReturnedEvent): void {
    const rows = model.state.pending.filter((m) => m.delivered != null || m.waiting || m.flushing);
    for (const { text } of messages) {
        const at = rows.findIndex((m) => m.text === text);
        if (at < 0) continue;
        const [row] = rows.splice(at, 1);
        if (row.delivered == null && !row.waiting) returnedUnanswered.add(row.id);
        model.dispatchPane({ type: "PendingMessageRejected", id: row.id });
    }
}

export async function putInBox(blockId: string, data: WordsReturnedEvent): Promise<void> {
    // A box that is opening may read these words from the draft just now.
    await composerDraftRead(blockId);
    // Closed, with nothing of its own that would hide the draft: it finds them there.
    if (data.in_draft && !composerHoldsItsOwn(blockId)) return;
    const words = data.messages.map((m) => m.text).filter((text) => text.trim());
    // The files first, so that the tray holds a send for them; the words do not wait for it to have looked them up.
    await putInTray(blockId, data);
    if (words.length > 0) returnToComposer(blockId, words.join("\n\n"), data.draft_saved_at);
}

/** Each file once; the draft holds them no more. */
async function putInTray(blockId: string, { agent_id, messages }: WordsReturnedEvent): Promise<void> {
    const files = messages.flatMap((m) => m.files);
    if (files.length === 0) return;
    // Loaded here, as in `shutdown/return-unsent.ts`: the tray brings the app's global store with it.
    const { getAttachmentDraft } = await import("./attachments/attachment-draft");
    const tray = getAttachmentDraft(blockId);
    const kept = agent_id ? await takeDraftFiles(agent_id) : [];
    const has = new Set(tray.refs().map((f) => f.id));
    const add: AttachmentRef[] = [];
    for (const file of [...files, ...kept]) {
        if (!has.has(file.id)) add.push(file);
        has.add(file.id);
    }
    void tray.restoreRefs(add);
}
