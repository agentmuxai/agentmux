// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * ArrowUp on an empty composer takes back a message that is still waiting, wherever it waits.
 *
 * A message typed while the agent works is first held in the pane (`heldQueue`, taken back by `recallLatestHeld`)
 * until the next tool-call boundary, then handed to srv. An agent that runs one process per turn (a container agent,
 * a host agent on Codex) cannot take it before the turn ends, so srv keeps it in its own queue and says so
 * (`agent-message-queued`): the pane's "Waiting ... delivered when the agent's current turn ends" row, with "Stop it
 * and send now". From then on the pane holds nothing to take back. This takes it back from srv (`agentwithdraw`):
 * srv removes it under the lock the queue is drained under, so the answer is exact. `withdrawn: false` is "too late":
 * the message has gone to the agent (or was never the person's), nothing is restored, and the row stays.
 */

import { snapshot as paneSnapshot } from "@/app/store/agent-pane-state-store";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import type { PendingMessage } from "../../../agent-model/state";

/** What a recall hands back to the composer. */
export interface Recalled {
    text: string;
    attachments?: AttachmentRef[];
}

/** The latest message the person typed that srv has accepted and holds behind the agent's running process. */
function latestWaiting(pending: readonly PendingMessage[]): PendingMessage | undefined {
    // `system`: what the pane sent on AgentMux's behalf (its start-up document) is never the person's to take back.
    return [...pending].reverse().find((m) => m.enqueuedWhileBusy && m.flushing && m.waiting !== undefined && !m.system);
}

export interface WaitingRecall {
    blockId: string;
    systemMessages: Set<string>;
    attachmentsByMessage: Map<string, AttachmentRef[]>;
    /** Removes the pending row. */
    reject: (id: string) => void;
    log: (tag: string, text: string, level?: "info" | "error" | "warn") => void;
}

/** The take-back in flight for a pane. */
const inFlight = new Map<string, Promise<Recalled | null>>();

/** A take-back of the latest waiting message, or null when none waits. Never rejects. */
export function recallLatestWaiting(r: WaitingRecall): Promise<Recalled | null> | null {
    // A second ArrowUp before the answer takes nothing more and restores nothing: the first call's answer is the only one
    // the composer is given, so the text cannot be put in twice.
    if (inFlight.has(r.blockId)) return Promise.resolve(null);
    const entry = latestWaiting(paneSnapshot(r.blockId)?.pending ?? []);
    if (!entry) return null;
    const call = withdraw(r, entry).finally(() => inFlight.delete(r.blockId));
    inFlight.set(r.blockId, call);
    return call;
}

async function withdraw(r: WaitingRecall, entry: PendingMessage): Promise<Recalled | null> {
    let withdrawn = false;
    try {
        withdrawn = (await RpcApi.AgentWithdrawCommand(TabRpcClient, { blockid: r.blockId, message_id: entry.id })).withdrawn;
    } catch (err) {
        r.log("send", `could not take the waiting message back: ${String((err as Error)?.message ?? err)}`, "warn");
        return null;
    }
    if (!withdrawn) {
        r.log("send", "too late to take that message back: it has already gone to the agent", "info");
        return null;
    }
    // The send's answer already dropped the map entry, so the row's own list is the one that still holds the images.
    const attachments = entry.attachments ?? r.attachmentsByMessage.get(entry.id);
    r.attachmentsByMessage.delete(entry.id);
    r.systemMessages.delete(entry.id);
    r.reject(entry.id);
    return attachments?.length ? { text: entry.text, attachments } : { text: entry.text };
}
