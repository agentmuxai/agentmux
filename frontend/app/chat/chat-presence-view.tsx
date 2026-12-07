// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the Chat pane shows of presence and typing (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 3.3, 4.5): a
 * dot beside a member's name, and the line above the composer that says who is typing. The pane draws them through its
 * slots (`view/chat/chat-slots.ts`); the state is `chat-presence.ts`'s.
 */

import type { ChatPresenceState } from "@/types/rpc/ChatPresenceState";
import type { ChatPrincipal } from "@/types/rpc/ChatPrincipal";
import { Show, type JSX } from "solid-js";
import { chatMe, chatPresence } from "./chat-service";
import { typingText } from "./chat-presence";
import "./chat-presence.scss";

/** The words for a state, for a screen reader and the tooltip: the dot's colour is never the only signal. */
export function presenceLabel(state: ChatPresenceState, principal: ChatPrincipal): string {
    switch (state) {
        case "online":
            return "Online";
        case "away":
            return "Away";
        case "working":
            // An agent in a turn answers when its step ends (spec 3.6, mode 1).
            return principal.kind === "agent" ? "Working, answers when this step ends" : "Working";
        default:
            return "Offline";
    }
}

export function ChatPresenceDot(props: { conversation: string; principal: ChatPrincipal }): JSX.Element {
    const state = () => chatPresence.stateOf(props.conversation, props.principal);
    return (
        <span
            class="chat-presence-dot"
            data-state={state()}
            role="img"
            aria-label={presenceLabel(state(), props.principal)}
            title={presenceLabel(state(), props.principal)}
        />
    );
}

export function ChatTypingLine(props: { conversation: string }): JSX.Element {
    const text = () => typingText(chatPresence.typingNames(props.conversation, chatMe(), Date.now()));
    return (
        <div class="chat-typing-line" role="status" aria-live="polite">
            <Show when={text() !== ""}>{text()}…</Show>
        </div>
    );
}
