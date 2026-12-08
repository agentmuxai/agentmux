// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The places other parts of Chat fill in without editing the pane: a line above the composer (who is typing), a dot beside
// a member's name (presence), something inside a message (attachments), something inside the composer (an attach button),
// and what the composer does as the person types (a typing hint). The pane draws each where it belongs and nothing when it
// is empty, so presence, notifications and attachments are separate changes.

import { createSignal, type JSX } from "solid-js";
import type { ChatAttachmentRef, ChatMessage, ChatPrincipal } from "./chat-model";

export interface ChatSlots {
    /** Under the author's name in a message run and in member lists: a presence dot for the principal. */
    presence?: (principal: ChatPrincipal) => JSX.Element;
    /** Above the composer: "X is typing" for a conversation. */
    typingLine?: (conversation: string) => JSX.Element;
    /** Inside a message, after its text: attachments (an image inline, files as chips). */
    messageExtras?: (message: ChatMessage) => JSX.Element;
    /** Inside the composer, beside Send: an attach button. */
    composerExtras?: (conversation: string) => JSX.Element;
    /** Called as the person types in a conversation (a typing hint to the store; the receiver throttles). */
    onTyping?: (conversation: string) => void;
    /** Files pasted into or dropped on the composer. Returns true when it took them. */
    onFiles?: (conversation: string, files: File[]) => boolean;
    /** Above the composer's box: the files waiting to be sent. */
    attachmentTray?: (conversation: string) => JSX.Element;
    /** How many files wait for the next send (reactive): a message may be only files. */
    attachmentCount?: (conversation: string) => number;
    /** At send: the files that go with the message and leave the draft. While one is still uploading it takes nothing and
     *  says so; `restore` puts them back when the message is refused. */
    takeAttachments?: (conversation: string) => { refs: ChatAttachmentRef[]; uploading: boolean; restore: () => void };
}

const [slots, setSlots] = createSignal<ChatSlots>({});

/** What is filled in now. */
export const chatSlots = slots;

/** Adds slots (a later one replaces an earlier of the same name); returns the way to take them out again. */
export function registerChatSlots(add: ChatSlots): () => void {
    const before = slots();
    setSlots({ ...before, ...add });
    return () => setSlots((now) => {
        const next = { ...now };
        for (const key of Object.keys(add) as (keyof ChatSlots)[]) {
            if (next[key] === add[key]) delete next[key];
        }
        return next;
    });
}
