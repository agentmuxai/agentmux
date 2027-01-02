// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * srv is told what a pane holds as "Queued". A quit or a restart closes the windows without asking their pages, and srv
 * then puts what is left into the agent's message box (`sagas/queued_copy.rs`). It drops a message itself when that is
 * sent to the agent; every other way out of the queue is said here.
 */

import { addEventListener as addPaneEventListener } from "@/app/store/agent-pane-state-store";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import type { CommandAgentQueuedCopyData } from "@/types/rpc/CommandAgentQueuedCopyData";

/** The messages srv has a copy of. */
const copied = new Set<string>();
let watching = false;

function tell(data: CommandAgentQueuedCopyData): void {
    void (async () => RpcApi.AgentQueuedCopyCommand(TabRpcClient, data))().catch((e) =>
        console.warn("[queued-copy] couldn't tell srv what is queued", e)
    );
}

export function keepQueuedCopy(
    blockId: string,
    item: { id: string; text: string; agent?: string },
    attachments?: AttachmentRef[]
): void {
    if (!watching) {
        watching = true;
        // A message that is taken off the conversation unsent, or given up on, is no longer queued.
        addPaneEventListener((block, event) => {
            if (event.type === "pending-accepted") copied.delete(event.id);
            else if ((event.type === "pending-rejected" || event.type === "pending-expired") && copied.has(event.id)) {
                dropQueuedCopy(block, event.id);
            }
        });
    }
    copied.add(item.id);
    tell({
        blockid: blockId,
        message_id: item.id,
        message: item.text,
        ...(attachments?.length ? { attachments } : {}),
        ...(item.agent ? { agent_id: item.agent } : {}),
    });
}

export function dropQueuedCopy(blockId: string, messageId: string): void {
    copied.delete(messageId);
    tell({ blockid: blockId, message_id: messageId });
}
