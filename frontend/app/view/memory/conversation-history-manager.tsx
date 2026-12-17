// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Mind pane's Conversation history section: the same HistoryStorage pane Audit → Storage shows, reused here.

import type { JSX } from "solid-js";
import { PaneBody, PaneScroll } from "@/app/element/ui";
import { HistoryStorage } from "@/app/view/audit/storage/history-storage";
import "@/app/view/audit/history-sections.scss";
import "@/app/view/warden-shared/warden-manager-chrome.scss";
import "./conversation-history-manager.scss";

export function ConversationHistoryManager(props: { visible: boolean }): JSX.Element {
    return (
        <PaneBody class="conversation-history-manager">
            <PaneScroll>
                <div class="warden-history conversation-history-body">
                    <HistoryStorage visible={props.visible} />
                </div>
            </PaneScroll>
        </PaneBody>
    );
}

ConversationHistoryManager.displayName = "ConversationHistoryManager";
