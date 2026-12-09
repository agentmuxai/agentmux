// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The list that completes `@na` above the composer: arrows move, Enter or Tab takes, Escape closes, and a click takes
// without the box losing the caret.

import { createMemo, createSignal, createUniqueId, For, Show, type Accessor, type JSX } from "solid-js";
import { Button, Tag } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { completeMention, mentionAt, mentionCandidates, type MentionCandidate } from "./chat-mentions";
import { principalKeyOf, type ChatConversation } from "./chat-model";
import { chatSelf } from "./chat-store";

export function createMentionCompletion(conversation: Accessor<ChatConversation>, apply: (text: string, caret: number) => void) {
    const listId = createUniqueId();
    const [at, setAt] = createSignal<{ start: number; caret: number; query: string; text: string } | null>(null);
    const [index, setIndex] = createSignal(0);
    const candidates = createMemo(() => {
        const found = at();
        const self = chatSelf();
        return found && self ? mentionCandidates(conversation(), principalKeyOf(self), found.query) : [];
    });
    const close = () => void setAt(null);
    /** Call with the box's text and caret as they change. */
    function track(text: string, caret: number): void {
        const found = mentionAt(text, caret);
        if (found?.query !== at()?.query) setIndex(0);
        setAt(found ? { ...found, caret, text } : null);
    }
    function pick(candidate: MentionCandidate): void {
        const found = at();
        if (!found) return;
        const next = completeMention(found.text, found.start, found.caret, candidate.handle);
        close();
        apply(next.text, next.caret);
    }
    /** True when the key was the list's. */
    function onKeyDown(e: KeyboardEvent): boolean {
        const list = candidates();
        if (list.length === 0 || e.isComposing) return false;
        if (e.key === "ArrowDown" || e.key === "ArrowUp") setIndex((i) => (i + (e.key === "ArrowDown" ? 1 : list.length - 1)) % list.length);
        else if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") pick(list[Math.min(index(), list.length - 1)]);
        else if (e.key === "Escape") close();
        else return false;
        e.preventDefault();
        e.stopPropagation();
        return true;
    }
    const activeId = () => (candidates().length ? `${listId}-${index()}` : undefined);
    return { listId, candidates, index, activeId, track, pick, close, onKeyDown };
}

export function MentionList(props: { completion: ReturnType<typeof createMentionCompletion> }): JSX.Element {
    return (
        <Show when={props.completion.candidates().length > 0}>
            <ul class="chat-mentions" id={props.completion.listId} role="listbox" aria-label={t("chat.mentions.aria")}>
                <For each={props.completion.candidates()}>
                    {(candidate, i) => (
                        <li id={`${props.completion.listId}-${i()}`} role="option" aria-selected={props.completion.index() === i()}>
                            <Button
                                variant="row"
                                class="chat-mention"
                                tabIndex={-1}
                                onMouseDown={(e) => e.preventDefault()}
                                onClick={() => props.completion.pick(candidate)}
                            >
                                <span class="chat-mention-handle">@{candidate.handle}</span>
                                <Show when={candidate.principal} fallback={<span class="chat-mention-note">{t("chat.mentions.channel")}</span>}>
                                    {(p) => <Tag size="xs">{t(`chat.badge.${p().kind}`)}</Tag>}
                                </Show>
                            </Button>
                        </li>
                    )}
                </For>
            </ul>
        </Show>
    );
}
