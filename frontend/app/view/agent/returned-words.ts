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

/** Watch for messages that come to, or leave, the pane of `blockId`; returns what stops it. */
export function registerReturnedWords(blockId: string, model: Pick<AgentPaneModel, "state" | "dispatchPane">): () => void {
    const stop = onMuxEvent(
        WpsEvent.AgentWordsReturned,
        (data) => {
            if (data.from_block === blockId) unlist(model, data);
            if (data.to_block === blockId) void putInBox(blockId, data);
        },
        MOS.makeORef("block", blockId)
    );
    return () => stop?.();
}

/** The rows of the messages srv had: not those this window still holds, which it sends or keeps itself. */
function unlist(model: Pick<AgentPaneModel, "state" | "dispatchPane">, { messages }: WordsReturnedEvent): void {
    const rows = model.state.pending.filter((m) => m.delivered != null || m.waiting);
    for (const { text } of messages) {
        const at = rows.findIndex((m) => m.text === text);
        if (at >= 0) model.dispatchPane({ type: "PendingMessageRejected", id: rows.splice(at, 1)[0].id });
    }
}

async function putInBox(blockId: string, data: WordsReturnedEvent): Promise<void> {
    // A box that is opening may read these words from the draft just now.
    await composerDraftRead(blockId);
    // Closed, with nothing of its own that would hide the draft: it finds them there.
    if (data.in_draft && !composerHoldsItsOwn(blockId)) return;
    const words = data.messages.map((m) => m.text).filter((text) => text.trim());
    // The files first: a message sent before the tray has them would go without them.
    await putInTray(blockId, data);
    if (words.length > 0) returnToComposer(blockId, words.join("\n\n"));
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
    await tray.restoreRefs(add);
}
