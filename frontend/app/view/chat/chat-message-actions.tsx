// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a message in the timeline carries besides its text (spec §3.3): the quote of the message it replies to, its
// reactions, and the buttons to react, reply, edit and delete it. A delete asks in a panel under the message, never in a
// modal, and a row of emoji opens there too.

import { createMemo, createSignal, For, Show, type JSX } from "solid-js";
import { Button, ConfirmPanel, IconButton, TextInput } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { actionError, actionsFor, closeRowPanel, isFolded, rowPanel, setActionError, startCompose, toggleFolded, toggleRowPanel } from "./chat-compose-state";
import { principalKeyOf, type ChatConversation, type ChatMessage, type ChatReaction } from "./chat-model";
import { chatSelf, deleteMessage, jumpToMessage, messagesOf, setReaction, type SendResult } from "./chat-store";

/** The emoji one click away; any other can be typed beside them. */
export const QUICK_EMOJI = ["👍", "❤️", "😂", "🎉", "👀", "✅"] as const;

/** The first line of a message, for a quote or the composer's banner. */
export function snippetOf(message: ChatMessage): string {
    if (message.deleted) return t("chat.timeline.deleted");
    if (isFolded(message)) return t("chat.blocked.hidden");
    return message.body.split("\n").find((line) => line.trim()) ?? t("chat.actions.filesOnly");
}

export function authorLabel(message: ChatMessage): string {
    const self = chatSelf();
    return self && principalKeyOf(self) === principalKeyOf(message.author) ? t("chat.timeline.you") : message.author.name;
}

/** In place of a blocked sender's message, with the way to see it and to fold it again. */
export function BlockedNotice(props: { message: ChatMessage }): JSX.Element {
    const folded = () => isFolded(props.message);
    return (
        <div class="chat-blocked">
            <Show when={folded()}>
                <span>{t("chat.blocked.hidden")}</span>
            </Show>
            <Button tone="quiet" density="compact" onClick={() => toggleFolded(props.message.id)}>
                {t(folded() ? "chat.blocked.show" : "chat.blocked.hide")}
            </Button>
        </div>
    );
}

/** The message replied to, above the reply: a click shows it, reading older pages if it has to. */
export function ReplyQuote(props: { message: ChatMessage }): JSX.Element {
    const quoted = createMemo(() => messagesOf(props.message.conversation).find((m) => m.id === props.message.reply_to));
    return (
        <Show when={props.message.reply_to && !props.message.deleted}>
            <Button variant="row" class="chat-quote" icon="reply" onClick={() => jumpToMessage(props.message.conversation, props.message.reply_to!)}>
                <Show when={quoted()} fallback={<span class="chat-quote-text">{t("chat.actions.earlierMessage")}</span>}>
                    {(m) => (
                        <>
                            <span class="chat-quote-author">{authorLabel(m())}</span>
                            <span class="chat-quote-text">{snippetOf(m())}</span>
                        </>
                    )}
                </Show>
            </Button>
        </Show>
    );
}

async function run(message: ChatMessage, action: () => Promise<SendResult>): Promise<void> {
    setActionError(message.id, null);
    const result = await action();
    if (result.ok === false) setActionError(message.id, result.refused);
}

function reactedByMe(reaction: ChatReaction | undefined): boolean {
    const self = chatSelf();
    return !!self && !!reaction?.by.some((p) => principalKeyOf(p) === principalKeyOf(self));
}

function toggleReaction(message: ChatMessage, emoji: string): Promise<void> {
    const mine = reactedByMe(message.reactions.find((r) => r.emoji === emoji));
    return run(message, () => setReaction(message, emoji, !mine));
}

function Reactions(props: { message: ChatMessage; canReact: boolean }): JSX.Element {
    const names = (r: ChatReaction) => r.by.map((p) => p.name).join(", ");
    return (
        <Show when={props.message.reactions.length > 0 && !props.message.deleted}>
            <div class="chat-reactions">
                <For each={props.message.reactions}>
                    {(r) => (
                        <Button
                            density="compact"
                            class="chat-reaction"
                            pressed={reactedByMe(r)}
                            disabled={!props.canReact}
                            {...(props.canReact ? tip(names(r)) : {})}
                            aria-label={t("chat.actions.reactionBy", { emoji: r.emoji, count: r.by.length, names: names(r) })}
                            onClick={() => toggleReaction(props.message, r.emoji)}
                        >
                            {r.emoji} {r.by.length}
                        </Button>
                    )}
                </For>
            </div>
        </Show>
    );
}

function EmojiRow(props: { message: ChatMessage }): JSX.Element {
    const [other, setOther] = createSignal("");
    const pick = (emoji: string) => {
        closeRowPanel();
        if (!reactedByMe(props.message.reactions.find((r) => r.emoji === emoji))) void toggleReaction(props.message, emoji);
    };
    return (
        <div
            class="chat-emoji-row"
            role="group"
            aria-label={t("chat.actions.react")}
            onKeyDown={(e) => {
                if (e.key !== "Escape") return;
                e.stopPropagation();
                closeRowPanel();
            }}
        >
            <For each={QUICK_EMOJI}>
                {(emoji) => (
                    <Button density="compact" onClick={() => pick(emoji)}>
                        {emoji}
                    </Button>
                )}
            </For>
            <TextInput
                class="chat-emoji-other"
                density="compact"
                value={other()}
                maxLength={16}
                placeholder={t("chat.actions.otherEmoji")}
                aria-label={t("chat.actions.otherEmoji")}
                onInput={(e) => setOther(e.currentTarget.value)}
                onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.isComposing && other().trim()) pick(other().trim());
                }}
            />
        </div>
    );
}

function Toolbar(props: { conversation: ChatConversation; message: ChatMessage }): JSX.Element {
    const can = () => actionsFor(props.conversation, props.message, chatSelf());
    return (
        <Show when={can().reply}>
            <div class="chat-actions" role="toolbar" aria-label={t("chat.actions.toolbar")}>
                <IconButton density="compact" icon="face-smile" label={t("chat.actions.react")} onClick={() => toggleRowPanel(props.message.id, "react")} />
                <IconButton density="compact" icon="reply" label={t("chat.actions.reply")} onClick={() => startCompose("reply", props.message)} />
                <Show when={can().edit}>
                    <IconButton density="compact" icon="pen" label={t("chat.actions.edit")} onClick={() => startCompose("edit", props.message)} />
                </Show>
                <Show when={can().remove}>
                    <IconButton density="compact" icon="trash" label={t("chat.actions.delete")} onClick={() => toggleRowPanel(props.message.id, "delete")} />
                </Show>
            </div>
        </Show>
    );
}

/** Below a message's text: its reactions, the panel that is open on it, and why a change did not happen. */
export function MessageActions(props: { conversation: ChatConversation; message: ChatMessage }): JSX.Element {
    const can = () => actionsFor(props.conversation, props.message, chatSelf());
    return (
        <>
            <Reactions message={props.message} canReact={can().react} />
            <Toolbar conversation={props.conversation} message={props.message} />
            <Show when={rowPanel(props.message.id) === "react" && can().react}>
                <EmojiRow message={props.message} />
            </Show>
            <Show when={rowPanel(props.message.id) === "delete" && can().remove}>
                <ConfirmPanel
                    destructive
                    title={t("chat.actions.deleteAsk")}
                    confirmLabel={t("chat.actions.delete")}
                    cancelLabel={t("chat.actions.cancel")}
                    onCancel={closeRowPanel}
                    onConfirm={async () => {
                        await run(props.message, () => deleteMessage(props.message));
                        closeRowPanel();
                    }}
                >
                    {t("chat.actions.deleteBody")}
                </ConfirmPanel>
            </Show>
            <Show when={actionError(props.message.id)}>
                {(why) => (
                    <span class="chat-message-state chat-message-state--failed" role="alert">
                        {t("chat.actions.failed", { reason: why() })}
                    </span>
                )}
            </Show>
        </>
    );
}
