// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which conversation a Chat pane is showing right now, so a message in it raises no toast
 * (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.6: "never for the one in view and focused").
 *
 * A pane reports its conversation while it is visible (`reportChatView(paneId, conversation)`) and takes it back when it
 * is hidden or closed (`reportChatView(paneId, null)`). The window's own state (in front, the person here) is asked
 * when the answer is needed, so a pane never has to follow it.
 */

import { makeWindowFocusSignal } from "@/app/window/window-focus";
import { createSignal } from "solid-js";

const viewed = new Map<string, string>();
let inFront: (() => boolean) | null = null;

/** The pane `paneId` shows `conversation`, or nothing (null). */
export function reportChatView(paneId: string, conversation: string | null): void {
    if (conversation === null) viewed.delete(paneId);
    else viewed.set(paneId, conversation);
}

/** Whether some visible pane shows `conversation` and the window is in front. */
export function conversationInViewAndFocused(conversation: string, windowInFront: () => boolean = defaultInFront): boolean {
    for (const shown of viewed.values()) {
        if (shown === conversation) return windowInFront();
    }
    return false;
}

function defaultInFront(): boolean {
    inFront ??= makeWindowFocusSignal();
    return inFront();
}

const [asked, setAsked] = createSignal<{ paneId: string } | null>(null);

/** The pane last asked, from outside it, to show the conversation it was given. Each ask is a change. */
export const chatPaneAsked = asked;

/** A pane given the conversation it already had sees no change, so a narrow one is asked to leave its list. */
export function askChatPane(paneId: string): void {
    setAsked({ paneId });
}

/** For tests. */
export function resetChatViews(): void {
    viewed.clear();
}
