// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status bar's Chat item (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.6): the unread total across the
 * conversations that are not muted, with the mentions among them. Nothing while there is nothing unread. A click opens
 * Chat when a pane can (`openChat`); the count is srv's, kept by `app/chat/chat-service.ts`.
 */

import { chatStatusText } from "@/app/chat/chat-notify";
import { chatNotifier, openChat } from "@/app/chat/chat-service";
import { Show, type JSX } from "solid-js";

export function ChatStatus(): JSX.Element {
    const totals = chatNotifier.totals;
    const open = () => void openChat(null);
    return (
        <Show when={totals().unread > 0}>
            <div
                class="status-bar-item status-chat clickable"
                classList={{ "status-chat--mention": totals().mentions > 0 }}
                role="button"
                tabIndex={0}
                data-tip={chatStatusText(totals().unread, totals().mentions)}
                aria-label={chatStatusText(totals().unread, totals().mentions)}
                onClick={open}
                onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        open();
                    }
                }}
            >
                <span class="status-icon" aria-hidden="true">
                    <i class="fa fa-message" />
                </span>
                <span>{totals().unread}</span>
                <Show when={totals().mentions > 0}>
                    <span class="status-chat-mentions" aria-hidden="true">
                        @{totals().mentions}
                    </span>
                </Show>
            </div>
        </Show>
    );
}

ChatStatus.displayName = "ChatStatus";
