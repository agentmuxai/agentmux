// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane's unsent text and files belong to the agent they were written for. When another agent takes the pane
 * (Back to My Agents, then open another), the text leaves the pane (the first agent's own draft keeps it,
 * agent-input-history.ts) and the files are set aside until that agent is back in this pane.
 */

import { getAttachmentDraft } from "./attachments/attachment-draft";
import { readSession, setComposerDraft, setStashedDraft, writeSession } from "./reload-persistence";

const OWNER_KEY = "agentmux:composer-owner:";
/** The copy in memory, for a page whose storage is off; the stored one is for a reload. */
const owners = new Map<string, string>();

/** Call before the composer of `blockId` reads its draft or its tray, with the agent now in the pane. */
export function claimComposer(blockId: string, agentId: string): void {
    const previous = owners.get(blockId) ?? readSession<string>(OWNER_KEY + blockId);
    owners.set(blockId, agentId);
    if (previous === agentId) return;
    writeSession(OWNER_KEY + blockId, agentId);
    if (previous === undefined) return;
    setComposerDraft(blockId, "");
    setStashedDraft(blockId, "");
    getAttachmentDraft(blockId).handOver(previous, agentId);
}
