// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The rail of a Chat pane: the conversations, in sections (Channels, Messages, Groups, System), each with its unread count
// (spec §3.3). A click shows that conversation in this pane; "open in a new pane" (the small button, or a middle click)
// opens it beside, as a pane of its own.

import clsx from "clsx";
import { For, Show, type JSX } from "solid-js";
import { Button, IconButton, Tag } from "@/app/element/ui";
import { UiIcon } from "@/app/element/ui/shared";
import { t } from "@/app/i18n/i18n";
import { RAIL_SECTIONS, type ChatConversation, type ChatConversationKind } from "./chat-model";

const KIND_ICON: Record<ChatConversationKind, string> = {
    channel: "hashtag",
    dm: "user",
    group: "user-group",
    system: "inbox",
};

/** The conversations of a section, most recent first, then by name. */
export function sectionConversations(all: readonly ChatConversation[], kinds: readonly ChatConversationKind[]): ChatConversation[] {
    return all
        .filter((c) => kinds.includes(c.kind))
        .slice()
        .sort((a, b) => b.last_message_at - a.last_message_at || a.name.localeCompare(b.name));
}

export interface ChatRailProps {
    conversations: readonly ChatConversation[];
    selected: string | null;
    onSelect: (id: string) => void;
    onOpenInPane: (id: string) => void;
    /** Starts a new conversation (the plus above the list). */
    onNew?: () => void;
}

function unreadLabel(c: ChatConversation): string {
    const parts: string[] = [];
    if (c.unread > 0) parts.push(t("chat.rail.unread", { count: c.unread }));
    if (c.mentions > 0) parts.push(t("chat.rail.mentions", { count: c.mentions }));
    if (c.muted) parts.push(t("chat.rail.muted"));
    return parts.join(", ");
}

export function ChatRail(props: ChatRailProps): JSX.Element {
    return (
        <nav class="chat-rail" aria-label={t("chat.rail.aria")}>
            <Show when={props.onNew}>
                <div class="chat-rail-tools">
                    <Button density="compact" icon="plus" onClick={() => props.onNew?.()}>
                        {t("chat.rail.new")}
                    </Button>
                </div>
            </Show>
            <Show when={props.conversations.length > 0} fallback={<p class="chat-rail-empty">{t("chat.rail.empty")}</p>}>
                <For each={RAIL_SECTIONS}>
                    {(section) => {
                        const rows = () => sectionConversations(props.conversations, section.kinds);
                        return (
                            <Show when={rows().length > 0}>
                                <section class="chat-rail-section" data-section={section.id}>
                                    <h3 class="chat-rail-heading">{t(section.labelKey)}</h3>
                                    <ul class="chat-rail-list">
                                        <For each={rows()}>
                                            {(c) => (
                                                <li class="chat-rail-row" data-selected={props.selected === c.id ? "true" : undefined}>
                                                    <Button
                                                        variant="row"
                                                        class={clsx("chat-rail-item", c.unread > 0 && !c.muted && "chat-rail-item--unread", c.muted && "chat-rail-item--muted")}
                                                        aria-current={props.selected === c.id ? "true" : undefined}
                                                        aria-label={[c.name, unreadLabel(c)].filter(Boolean).join(", ")}
                                                        onClick={() => props.onSelect(c.id)}
                                                        onAuxClick={(e) => {
                                                            if (e.button === 1) {
                                                                e.preventDefault();
                                                                props.onOpenInPane(c.id);
                                                            }
                                                        }}
                                                    >
                                                        <UiIcon name={KIND_ICON[c.kind]} />
                                                        <span class="chat-rail-name">{c.name}</span>
                                                        <Show when={c.mentions > 0}>
                                                            <Tag tone="warn" size="xs" class="chat-rail-badge" aria-hidden="true">
                                                                @{c.mentions}
                                                            </Tag>
                                                        </Show>
                                                        <Show when={c.unread > 0}>
                                                            <Tag tone="accent" size="xs" class="chat-rail-badge" aria-hidden="true">
                                                                {c.unread}
                                                            </Tag>
                                                        </Show>
                                                    </Button>
                                                    <IconButton
                                                        class="chat-rail-open"
                                                        density="compact"
                                                        icon="arrow-up-right-from-square"
                                                        label={t("chat.rail.openInPane")}
                                                        onClick={() => props.onOpenInPane(c.id)}
                                                    />
                                                </li>
                                            )}
                                        </For>
                                    </ul>
                                </section>
                            </Show>
                        );
                    }}
                </For>
            </Show>
        </nav>
    );
}
ChatRail.displayName = "ChatRail";
