// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The timeline of one conversation (spec §3.3): messages grouped by day and by author run, the author's name with a badge
// for a person or an agent, your own messages marked, a "New messages" divider before the first unread one, and the scroll
// kept where the reader is: at the newest message when they are there, left alone when they are reading above.

import { createEffect, createMemo, createSignal, For, on, onCleanup, Show, type JSX } from "solid-js";
import { Button, EmptyState, Pill } from "@/app/element/ui";
import { Markdown } from "@/app/element/markdown";
import { t } from "@/app/i18n/i18n";
import type { ChatConversation, ChatMessage } from "./chat-model";
import { closeRowPanel, isFolded, rowPanel } from "./chat-compose-state";
import { BlockedNotice, MessageActions, ReplyQuote } from "./chat-message-actions";
import { chatSlots } from "./chat-slots";
import { chatFailures, chatJump, chatSelf, firstUnreadId, hasOlder, isLocalOnly, loadMessages, loadOlder, markRead, messagesOf, resendMessage } from "./chat-store";
import { buildTimeline, dayOf, type TimelineItem } from "./chat-timeline-model";

const NEAR_BOTTOM_PX = 48;

export function formatTime(time: number): string {
    return new Date(time).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}

/** "Today", "Yesterday", or the date. */
function dayLabel(day: number, now: number = Date.now()): string {
    const today = dayOf(now);
    if (day === today) return t("chat.timeline.today");
    if (day === dayOf(today - 1)) return t("chat.timeline.yesterday");
    const sameYear = new Date(day).getFullYear() === new Date(now).getFullYear();
    return new Date(day).toLocaleDateString([], { weekday: "long", month: "long", day: "numeric", ...(sameYear ? {} : { year: "numeric" }) });
}

function MessageBody(props: { message: ChatMessage }): JSX.Element {
    return (
        <Show when={!props.message.deleted} fallback={<p class="chat-message-deleted">{t("chat.timeline.deleted")}</p>}>
            <div class="chat-message-text">
                <Markdown text={props.message.body} scrollable={false} highlight linkIcons />
            </div>
        </Show>
    );
}

function MessageState(props: { message: ChatMessage }): JSX.Element {
    // By client id for a send that failed here, by id for a resend of a stored message.
    const reason = () => chatFailures()[props.message.client_id ?? props.message.id];
    return (
        <>
            <Show when={props.message.state === "sending"}>
                <span class="chat-message-state">{t("chat.state.sending")}</span>
            </Show>
            <Show when={props.message.state === "held"}>
                <span class="chat-message-state">{t("chat.state.held")}</span>
            </Show>
            <Show when={props.message.state === "failed"}>
                <span class="chat-message-state chat-message-state--failed" role="alert">
                    {reason() ? t("chat.state.failedWhy", { reason: reason() }) : t("chat.state.failed")}
                    <Button tone="quiet" density="compact" icon="rotate-right" onClick={() => resendMessage(props.message)}>
                        {t("chat.state.resend")}
                    </Button>
                </span>
            </Show>
        </>
    );
}

function MessageRow(props: { message: ChatMessage; conversation: ChatConversation }): JSX.Element {
    const message = props.message;
    // Escape closes what is open on the message, from its button or from inside, and is not also the pane's Escape.
    const onKeyDown = (e: KeyboardEvent) => {
        if (e.key !== "Escape" || !rowPanel(message.id)) return;
        e.stopPropagation();
        closeRowPanel();
    };
    return (
        <div class="chat-message" classList={{ "chat-message--found": chatJump()?.id === message.id }} data-message-id={message.id} data-state={message.state} onKeyDown={onKeyDown}>
            <Show when={message.collapsed && !message.deleted}>
                <BlockedNotice message={message} />
            </Show>
            <Show when={!isFolded(message)}>
                <ReplyQuote message={message} />
                <MessageBody message={message} />
                <Show when={message.edited && !message.deleted}>
                    <span class="chat-message-edited">{t("chat.timeline.edited")}</span>
                </Show>
                {chatSlots().messageExtras?.(message)}
                <MessageState message={message} />
                <MessageActions conversation={props.conversation} message={message} />
            </Show>
        </div>
    );
}

/** One author's run of messages under their name, a badge for a person or an agent, and the time of the first. */
function MessageRun(props: { item: Extract<TimelineItem, { kind: "run" }>; conversation: ChatConversation }): JSX.Element {
    const own = () => props.item.author.id === chatSelf()?.id && props.item.author.kind === chatSelf()?.kind;
    return (
        <article class="chat-run" classList={{ "chat-run--own": own() }} data-author-kind={props.item.author.kind}>
            <header class="chat-run-head">
                <span class="chat-run-author">{own() ? t("chat.timeline.you") : props.item.author.name}</span>
                {chatSlots().presence?.(props.item.author)}
                <Pill tone={props.item.author.kind === "person" ? "neutral" : "accent"}>
                    {t(`chat.badge.${props.item.author.kind}`)}
                </Pill>
                <time class="chat-run-time" dateTime={new Date(props.item.messages[0].created).toISOString()}>
                    {formatTime(props.item.messages[0].created)}
                </time>
            </header>
            <For each={props.item.messages}>{(message) => <MessageRow message={message} conversation={props.conversation} />}</For>
        </article>
    );
}

function TimelineItemView(props: { item: TimelineItem; conversation: ChatConversation }): JSX.Element {
    const item = props.item;
    if (item.kind === "day") {
        return (
            <div class="chat-day" role="separator">
                <span>{dayLabel(item.day)}</span>
            </div>
        );
    }
    if (item.kind === "unread") {
        return (
            <div class="chat-unread" role="separator" aria-label={t("chat.timeline.newMessages")}>
                <span>{t("chat.timeline.newMessages")}</span>
            </div>
        );
    }
    // Through `props`, not `item`: a run keeps its row while messages join it.
    return <MessageRun item={props.item as Extract<TimelineItem, { kind: "run" }>} conversation={props.conversation} />;
}

/**
 * The rows, matched by key: the timeline is laid out again at every change, and a row drawn anew would lose what is typed
 * in it, the caret and the selection.
 */
function TimelineRows(props: { items: TimelineItem[]; conversation: ChatConversation }): JSX.Element {
    const byKey = createMemo(() => new Map(props.items.map((i) => [i.key, i])));
    return (
        <For each={props.items.map((i) => i.key)}>
            {(key) => {
                // The last item seen under this key: a row on its way out is not asked for an item that is gone.
                const item = createMemo<TimelineItem>((was) => byKey().get(key) ?? was, byKey().get(key)!);
                return <TimelineItemView item={item()} conversation={props.conversation} />;
            }}
        </For>
    );
}

interface ChatTimelineProps {
    conversation: ChatConversation;
    /** The pane is the one showing: only then does reading mark messages read. */
    active: boolean;
}

/** What a conversation's timeline keeps: whether it has loaded, where the reader is, and what is below them. */
function createTimelineState(props: ChatTimelineProps, scroller: () => HTMLDivElement | undefined) {
    const [ready, setReady] = createSignal(false);
    const [failed, setFailed] = createSignal(false);
    const [atBottom, setAtBottom] = createSignal(true);
    // Whether the timeline has been scrolled to where this conversation opens. Until then `atBottom` says nothing about
    // what is on the screen, so nothing is marked read.
    const [placed, setPlaced] = createSignal(false);
    const [behind, setBehind] = createSignal(0);
    // The first message unread when this conversation was opened: the divider stays on it as the counts fall and as
    // more arrive (a count would move it forward with every arrival).
    const [unreadFrom, setUnreadFrom] = createSignal<string | null>(null);
    // The id as its own memo: the conversation object is replaced as counts change, the id is not.
    const conversationId = createMemo(() => props.conversation.id);
    const list = createMemo(() => messagesOf(conversationId()));

    const toBottom = () => {
        const el = scroller();
        if (el) el.scrollTop = el.scrollHeight;
    };
    function onScrolled(): void {
        const el = scroller();
        if (!el) return;
        const near = el.scrollHeight - el.scrollTop - el.clientHeight <= NEAR_BOTTOM_PX;
        setAtBottom(near);
        if (near) setBehind(0);
    }

    // What has been counted as arrived, and for which conversation.
    let seen = 0;
    let seenFor = "";
    createEffect(
        on(conversationId, (id) => {
            setReady(false);
            setPlaced(false);
            setFailed(false);
            setBehind(0);
            const unreadAtOpen = props.conversation.unread;
            setUnreadFrom(null);
            void loadMessages(id)
                .then(() => {
                    // Still the same conversation: a slow read must not set the divider for the one shown now.
                    if (conversationId() !== id) return;
                    setUnreadFrom(firstUnreadId(list(), unreadAtOpen, chatSelf()?.id));
                    seen = list().length;
                    seenFor = id;
                    setReady(true);
                    queueMicrotask(() => {
                        const divider = scroller()?.querySelector<HTMLElement>(".chat-unread");
                        if (divider) divider.scrollIntoView({ block: "start" });
                        else toBottom();
                        onScrolled();
                        if (conversationId() === id) setPlaced(true);
                    });
                })
                .catch(() => setFailed(true));
        }),
    );

    // A message that arrives: follow it when the reader is at the newest message; otherwise say how many are below.
    createEffect(
        on(list, (now) => {
            // Another conversation's messages are not arrivals: start counting from them.
            if (seenFor !== conversationId()) {
                seenFor = conversationId();
                seen = now.length;
                return;
            }
            const added = Math.max(0, now.length - seen);
            seen = now.length;
            if (!ready() || added === 0) return;
            if (atBottom()) queueMicrotask(toBottom);
            else setBehind((n) => n + added);
        }),
    );

    return { ready, placed, failed, atBottom, behind, unreadFrom, conversationId, list, toBottom, onScrolled };
}

/** Reading the newest message marks the conversation read, while the pane shows and the window is visible. */
function markReadWhileReading(props: ChatTimelineProps, state: ReturnType<typeof createTimelineState>): void {
    const lastStored = () => [...state.list()].reverse().find((m) => !isLocalOnly(m))?.id;
    const isVisible = () => typeof document === "undefined" || document.visibilityState !== "hidden";
    createEffect(() => {
        const last = lastStored();
        if (state.placed() && props.active && state.atBottom() && isVisible() && last && (props.conversation.unread > 0 || props.conversation.mentions > 0)) {
            void markRead(state.conversationId(), last);
        }
    });
    // Coming back to the window while at the newest message reads it.
    const onVisible = () => {
        const last = lastStored();
        if (isVisible() && props.active && state.placed() && state.atBottom() && last) void markRead(state.conversationId(), last);
    };
    document.addEventListener("visibilitychange", onVisible);
    onCleanup(() => document.removeEventListener("visibilitychange", onVisible));
}

/** A message a search found: scroll it into the middle of the timeline (it is marked for a moment by its own class). */
function scrollToFoundMessage(state: ReturnType<typeof createTimelineState>, scroller: () => HTMLDivElement | undefined): void {
    createEffect(
        on(chatJump, (jump) => {
            if (!jump || jump.conversation !== state.conversationId() || !state.ready()) return;
            queueMicrotask(() => {
                const found = [...(scroller()?.querySelectorAll<HTMLElement>("[data-message-id]") ?? [])].find((el) => el.dataset.messageId === jump.id);
                found?.scrollIntoView({ block: "center" });
            });
        }),
    );
}

export function ChatTimeline(props: ChatTimelineProps): JSX.Element {
    let scroller: HTMLDivElement | undefined;
    const state = createTimelineState(props, () => scroller);
    markReadWhileReading(props, state);
    scrollToFoundMessage(state, () => scroller);
    const [loadingOlder, setLoadingOlder] = createSignal(false);
    const items = createMemo(() => buildTimeline(state.list(), state.unreadFrom()));

    async function earlier(): Promise<void> {
        if (!scroller) return;
        setLoadingOlder(true);
        const before = scroller.scrollHeight - scroller.scrollTop;
        try {
            await loadOlder(state.conversationId());
        } finally {
            setLoadingOlder(false);
        }
        // Keep what the reader was looking at where it was.
        queueMicrotask(() => {
            if (scroller) scroller.scrollTop = scroller.scrollHeight - before;
        });
    }

    return (
        <div class="chat-timeline-wrap">
            <div class="chat-timeline" ref={scroller} onScroll={state.onScrolled} role="log" aria-live="polite" aria-label={props.conversation.name}>
                <Show when={state.failed()}>
                    <EmptyState variant="fill" icon="triangle-exclamation">
                        {t("chat.timeline.loadFailed")}
                    </EmptyState>
                </Show>
                <Show when={!state.failed() && !state.ready()}>
                    <EmptyState variant="fill" loading>
                        {t("chat.timeline.loading")}
                    </EmptyState>
                </Show>
                <Show when={state.ready() && state.list().length === 0}>
                    <EmptyState variant="fill" icon="comment">
                        {t("chat.timeline.empty")}
                    </EmptyState>
                </Show>
                <Show when={state.ready() && hasOlder(state.conversationId())}>
                    <div class="chat-earlier">
                        <Button tone="quiet" density="compact" icon="arrow-up" busy={loadingOlder()} onClick={() => earlier()}>
                            {t("chat.timeline.earlier")}
                        </Button>
                    </div>
                </Show>
                <TimelineRows items={state.ready() ? items() : []} conversation={props.conversation} />
            </div>
            <Show when={state.behind() > 0}>
                <div class="chat-jump">
                    <Button tone="accent" density="compact" icon="arrow-down" onClick={state.toBottom}>
                        {t("chat.timeline.behind", { count: state.behind() })}
                    </Button>
                </div>
            </Show>
        </div>
    );
}
ChatTimeline.displayName = "ChatTimeline";
