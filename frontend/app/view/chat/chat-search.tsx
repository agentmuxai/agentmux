// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Search in one conversation: a box and, under it, the messages that hold the words, newest first, each with the words
// marked. A click shows the message in the timeline (reading older pages if it is far back). It searches the local store
// from the time you joined, and nothing else.

import { createEffect, createSignal, For, on, onCleanup, Show, type JSX } from "solid-js";
import { Button, CloseButton, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { ChatMessage } from "./chat-model";
import { searchWords, snippetOf } from "./chat-search-model";
import { chatSelf, jumpToMessage, searchConversation } from "./chat-store";
import { formatTime } from "./chat-timeline";

/** How long the box waits after the last key before it searches. */
export const SEARCH_DEBOUNCE_MS = 250;

type Results = { query: string; messages: ChatMessage[]; more: boolean };

function Hit(props: { message: ChatMessage; query: string; current: boolean; onPick: () => void }): JSX.Element {
    const own = () => props.message.author.id === chatSelf()?.id && props.message.author.kind === chatSelf()?.kind;
    const author = () => (own() ? t("chat.timeline.you") : props.message.author.name);
    return (
        <li class="chat-search-hit">
            <Button
                variant="row"
                class="chat-search-hit-button"
                aria-current={props.current ? "true" : undefined}
                onClick={props.onPick}
            >
                <span class="chat-search-hit-head">
                    <span class="chat-search-hit-author">{author()}</span>
                    <time class="chat-search-hit-time" dateTime={new Date(props.message.created).toISOString()}>
                        {new Date(props.message.created).toLocaleDateString([], { month: "short", day: "numeric" })} {formatTime(props.message.created)}
                    </time>
                </span>
                <span class="chat-search-hit-text">
                    <For each={snippetOf(props.message.body, props.query)}>{(part) => (part.hit ? <mark>{part.text}</mark> : <>{part.text}</>)}</For>
                </span>
            </Button>
        </li>
    );
}

/** What a box of text has asked for, and what came back: the newest request wins, so a slow answer never replaces a newer one. */
function createSearch(conversation: () => string) {
    const [text, setText] = createSignal("");
    const [results, setResults] = createSignal<Results | null>(null);
    const [failed, setFailed] = createSignal(false);
    const [busy, setBusy] = createSignal(false);
    let request = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;

    async function run(query: string, before?: string): Promise<void> {
        const mine = ++request;
        setBusy(true);
        setFailed(false);
        try {
            const page = await searchConversation(conversation(), query, before);
            if (mine !== request) return;
            setResults((old) => ({ query, messages: before && old ? [...old.messages, ...page.messages] : page.messages, more: page.has_more }));
        } catch {
            if (mine === request) setFailed(true);
        } finally {
            if (mine === request) setBusy(false);
        }
    }

    createEffect(
        on(text, (value) => {
            clearTimeout(timer);
            if (searchWords(value).length === 0) {
                request += 1;
                setResults(null);
                setFailed(false);
                setBusy(false);
                return;
            }
            timer = setTimeout(() => void run(value), SEARCH_DEBOUNCE_MS);
        }),
    );
    onCleanup(() => {
        clearTimeout(timer);
        request += 1;
    });
    const more = () => {
        const r = results();
        const last = r?.messages.at(-1);
        if (r && last) void run(r.query, last.id);
    };
    return { text, setText, results, failed, busy, more };
}

export interface ChatSearchProps {
    conversation: string;
    onClose: () => void;
}

export function ChatSearch(props: ChatSearchProps): JSX.Element {
    const search = createSearch(() => props.conversation);
    const [picked, setPicked] = createSignal<string | null>(null);
    const [gone, setGone] = createSignal(false);
    const [jumpFailed, setJumpFailed] = createSignal(false);
    const pick = async (message: ChatMessage) => {
        setPicked(message.id);
        setGone(false);
        setJumpFailed(false);
        try {
            setGone(!(await jumpToMessage(props.conversation, message.id)));
        } catch {
            // A read that fails on the way (the pages before the message) does not make it gone: it may still be there.
            setJumpFailed(true);
        }
    };
    return (
        <section
            class="chat-search"
            aria-label={t("chat.search.label")}
            onKeyDown={(e) => {
                if (e.key !== "Escape") return;
                e.stopPropagation();
                props.onClose();
            }}
        >
            <div class="chat-search-bar">
                <TextInput
                    density="compact"
                    type="search"
                    autofocus
                    class="chat-search-input"
                    aria-label={t("chat.search.label")}
                    placeholder={t("chat.search.placeholder")}
                    value={search.text()}
                    onInput={(e) => search.setText(e.currentTarget.value)}
                />
                <CloseButton size="sm" label={t("chat.search.close")} onClick={props.onClose} />
            </div>
            <Show when={search.failed()}>
                <p class="chat-search-note" role="alert">
                    {t("chat.search.failed")}
                </p>
            </Show>
            <Show when={jumpFailed()}>
                <p class="chat-search-note" role="alert">
                    {t("chat.search.jumpFailed")}
                </p>
            </Show>
            <Show when={gone()}>
                <p class="chat-search-note" role="status">
                    {t("chat.search.gone")}
                </p>
            </Show>
            <Show when={search.results()}>
                {(results) => (
                    <div class="chat-search-results">
                        <Show when={results().messages.length > 0} fallback={<p class="chat-search-note">{search.busy() ? t("chat.search.searching") : t("chat.search.none")}</p>}>
                            <ul class="chat-search-list">
                                <For each={results().messages}>{(m) => <Hit message={m} query={results().query} current={picked() === m.id} onPick={() => pick(m)} />}</For>
                            </ul>
                            <Show when={results().more}>
                                <Button class="chat-search-more" density="compact" icon="arrow-down" busy={search.busy()} onClick={search.more}>
                                    {t("chat.search.more")}
                                </Button>
                            </Show>
                        </Show>
                    </div>
                )}
            </Show>
        </section>
    );
}
ChatSearch.displayName = "ChatSearch";
