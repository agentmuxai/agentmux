// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane's unsent text and files belong to the agent they were written for. When another agent takes the pane
 * (Back to My Agents, then open another), the text leaves the pane (the first agent's own draft keeps it,
 * agent-input-history.ts) and the files are set aside until that agent is back in this pane.
 */

import { onPaneLeft, whenPaneGone } from "@/app/util/pane-gone-delay";
import { paneStillInWindow } from "@/app/util/pane-in-window";
import { draftFits, flushAgentDraft, putDraftFirst } from "./agent-input-history";
import { getAttachmentDraft } from "./attachments/attachment-draft";
import { joinDraft } from "./composer-restore";
import { getComposerDraft, getStashedDraft, readSession, setComposerDraft, setStashedDraft, writeSession } from "./reload-persistence";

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

/**
 * While a recalled message is being edited, the agent's draft holds the edit, and what was being typed before is set
 * aside in this window only. A pane that moves takes just the draft, so what was set aside is put in front of it, and
 * what srv or another pane added to the draft stays. False when the two are too long for one draft, or srv did not take
 * it: the window's copies are then the only ones.
 */
function keepSetAside(blockId: string, agentId: string): Promise<boolean> {
    // Read now: by the time srv answers, the window's copies may be another agent's.
    const aside = getStashedDraft(blockId);
    if (!aside) return Promise.resolve(true);
    const shown = getComposerDraft(blockId) ?? "";
    if (!draftFits(shown.trim() ? joinDraft(aside, shown) : aside)) return Promise.resolve(false);
    return putDraftFirst(agentId, aside);
}

/** For a composer that went: forget this window's copy of its pane's text, once srv has it. */
const forgetters = new Map<string, () => void>();
// A tear-off says at once that the pane left: it can be back before the look below.
onPaneLeft((blockId) => forgetters.get(blockId)?.());

/**
 * Call when the composer of `blockId` goes. The text is written to the agent's draft; if the pane then turns out to have
 * left this window (torn off, moved away), the window's own copy is forgotten. Kept, it would be shown when the pane comes
 * back, hiding what was written meanwhile and saving over it with the next key. It stays when srv did not take the text:
 * the window's copy is then the only one.
 */
export function forgetDraftIfPaneLeaves(blockId: string, agentId: string): void {
    const asideKept = keepSetAside(blockId, agentId);
    const stored = Promise.all([flushAgentDraft(agentId), asideKept]).then(([saved, aside]) => saved && aside);
    const forget = () => {
        setComposerDraft(blockId, "");
        setStashedDraft(blockId, "");
    };
    forgetters.set(blockId, () => void stored.then((ok) => ok && forget()));
    void stored.then((ok) => {
        if (ok) whenPaneGone(() => paneStillInWindow(blockId), forget);
    });
}
