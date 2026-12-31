// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The pane's own failure row for a message that was refused: when it is raised, and what ends it. */

import { createSignal } from "solid-js";
import { snapshot as paneSnapshot } from "@/app/store/agent-pane-state-store";
import type { PaneFailure } from "@/app/store/agent-pane-state/types";
import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { waitsForKeyring } from "../unavailable/keyring-wait";
import { rowCanSendKept } from "./failure-accessory";
import { clearFailure, raiseFailure } from "./failure-writer";
import { isRefusedMessage, refersToEarlierFailure, refusedMessageFailure } from "./refused-message";
import { restoreRefusedSend } from "./refused-send-restore";

/** srv raises a refusal's failure row along with the refusal; this is how long the pane waits to see it. */
const REFUSAL_ROW_WAIT_MS = 1_000;

interface Pane {
    blockId: string;
    model: Pick<AgentPaneModel, "dispatchPane">;
}

export interface Refusal {
    text: string;
    attachments: AttachmentRef[] | undefined;
    why: string;
    sentAt: number;
    /** The row that was up before the send cleared it. */
    before: PaneFailure | null;
    /** A refused Retry, whose message is still in the conversation, so the row offers Retry. */
    stillShown: boolean;
}

/** The person's last message that srv took, in each pane. */
const [taken, setTaken] = createSignal<ReadonlyMap<string, AcceptedSend>>(new Map());

export interface AcceptedSend {
    text: string;
    attachments: AttachmentRef[] | undefined;
    sentAt: number;
}

/** The last message of the person's that pane `blockId` sent and srv took (reactive). */
export function lastAccepted(blockId: string): AcceptedSend | undefined {
    return taken().get(blockId);
}

export interface RefusalRows {
    refused: (refusal: Refusal) => void;
    /** A message of the person's got through. */
    accepted: (text: string, attachments: AttachmentRef[] | undefined, sentAt: number) => void;
}

/** Two sends with one key are the same message: the same words with the same files. */
export const sameSend = (text: string, attachments: AttachmentRef[] | undefined): string => JSON.stringify([text, attachments ?? []]);

/** Panes with a refused message whose row is not up yet. A refused Retry is not counted: its turn's row returns at once. */
const [unsaid, setUnsaid] = createSignal<ReadonlySet<string>>(new Set());

/** Pane `blockId` has yet to say why a message was not sent (reactive). */
export function refusalUnsaid(blockId: string): boolean {
    return unsaid().has(blockId);
}

/** srv raises its own row with every refusal it makes one for; for the rest the pane says why itself. When the refusal
 *  points back at the row that was up before the send, that row returns, with its own actions. A row that is up is left
 *  there: srv's, or one that came back meanwhile with its own Retry (a network failure waiting for its API). Only the
 *  row of an earlier refused message gives way. Any message no row can send goes back to the composer with its
 *  attachments (the start-up document goes ahead of the next message); otherwise it stays kept, and Dismiss gives it back. */
function say(pane: Pane, { why, sentAt, before, stillShown }: Refusal): void {
    // The pane waits for the keyring: its panel says why and offers Unlock, so the message only goes back to the box.
    if (waitsForKeyring(pane.blockId)) {
        if (!stillShown) void restoreRefusedSend(pane.blockId);
        return;
    }
    const row = paneSnapshot(pane.blockId)?.failure;
    const stays = !!row && (row.at >= sentAt || !isRefusedMessage(row.data));
    const earlier = !row && refersToEarlierFailure(why) && before && !isRefusedMessage(before.data) ? before : null;
    if (!stays) {
        const failure = earlier?.data ?? refusedMessageFailure(why, stillShown);
        // `endsTurn: false`: the refused send's own turn is over already, and one running now is not its to end.
        raiseFailure(pane.model, { source: "command", failure, at: Date.now(), turnAttempted: earlier?.turnAttempted, endsTurn: false });
    }
    const up = paneSnapshot(pane.blockId)?.failure;
    // The pane's own row has no way to send, and neither does one brought back for a session that never opened.
    const canSend = !!up && !earlier && !isRefusedMessage(up.data) && rowCanSendKept(up.data.code);
    if (!stillShown && !canSend) void restoreRefusedSend(pane.blockId);
}

export function createRefusalRows(pane: Pane): RefusalRows {
    /** Refusals not said yet. */
    const waiting = new Map<string, { timer: ReturnType<typeof setTimeout>; before: PaneFailure | null; retry: boolean }>();
    const publish = () => {
        const has = [...waiting.values()].some((w) => !w.retry);
        setUnsaid((prev) => {
            if (prev.has(pane.blockId) === has) return prev;
            const next = new Set(prev);
            if (has) next.add(pane.blockId);
            else next.delete(pane.blockId);
            return next;
        });
    };
    const unwait = (key: string) => {
        clearTimeout(waiting.get(key)?.timer);
        waiting.delete(key);
    };
    return {
        refused(refusal) {
            const key = sameSend(refusal.text, refusal.attachments);
            // Refused again before the first was said: the first send had already cleared the row that was up.
            const before = refusal.before ?? waiting.get(key)?.before ?? null;
            unwait(key);
            const timer = setTimeout(() => {
                // Said first: what waits on an unsaid refusal must find its row already up.
                say(pane, { ...refusal, before });
                waiting.delete(key);
                publish();
            }, REFUSAL_ROW_WAIT_MS);
            waiting.set(key, { timer, before, retry: refusal.stillShown });
            publish();
        },
        accepted(text, attachments, sentAt) {
            setTaken((prev) => new Map(prev).set(pane.blockId, { text, attachments, sentAt }));
            // The same message got through before its refusal was said: there is nothing left to say. Another one's
            // refusal still is: that message has not gone.
            unwait(sameSend(text, attachments));
            publish();
            // A row already up for an earlier message is over: `TurnStart` takes it down for an idle send, and a held
            // message goes out without one.
            const row = paneSnapshot(pane.blockId)?.failure;
            if (row && row.at < sentAt && isRefusedMessage(row.data)) clearFailure(pane.model, { reason: "recovered" });
        },
    };
}
