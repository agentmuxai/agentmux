// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The composer (spec §3.3): a box that grows with the text, Enter sends, Shift+Enter breaks the line, and the draft of each
// conversation is kept (the pane keeps it in its meta). A message the store refuses (a credential in it, too long) is not
// sent and not lost: the text stays and the reason is shown under the box.
//
// The box grows by CSS alone (`field-sizing: content` on `.chat-composer-input`, up to its 8-line max-height). The old JS
// auto-grow wrote `height: auto`, read `getComputedStyle().lineHeight` and `scrollHeight`, then wrote the height on every
// keystroke: each read forced a layout of the timeline and the people rail below it (the lab measured ~12 layouts of
// "Size changed" plus ~4.7 scrollbar changes per key, task #49730). The agent composer grows the same CSS way
// (view/agent/styles/_pending-footer.scss). Chromium 123+; CEF ships ~133.

import { createEffect, createMemo, createSignal, on, Show, untrack, type Accessor, type JSX } from "solid-js";
import { Button, CloseButton, Notice, TextArea } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { focusWhenRendered } from "@/util/focusutil";
import { actionsFor, clearCompose, composeTarget, startCompose, type ComposeTarget } from "./chat-compose-state";
import { createMentionCompletion, MentionList } from "./chat-mention-completion";
import { authorLabel, snippetOf } from "./chat-message-actions";
import { CHAT_MAX_BODY, type ChatConversation, type ChatMessage } from "./chat-model";
import { chatSlots } from "./chat-slots";
import { chatSelf, editMessage, messagesOf, sendMessage } from "./chat-store";

interface ChatComposerProps {
    conversation: ChatConversation;
    /** The saved draft of this conversation. */
    draft: string;
    /** Keeps a draft for the conversation it was written in (not whichever is shown by the time it is kept). */
    onDraft: (conversation: string, text: string) => void;
}

/** What to tell a person about a refusal: the store's own words, except the codes the pane itself knows. */
function refusalText(reason: string): string {
    if (reason === "too-long") return t("chat.composer.tooLong", { max: CHAT_MAX_BODY });
    if (reason === "unavailable") return t("chat.composer.unavailable");
    return t("chat.composer.refused", { reason });
}

/** Why a message was not sent, under the box, until the person edits or dismisses it. */
function RefusalNotice(props: { text: string | null; onDismiss: () => void }): JSX.Element {
    return (
        <Show when={props.text}>
            {(why) => (
                <Notice tone="warning" onDismiss={props.onDismiss}>
                    {why()}
                </Notice>
            )}
        </Show>
    );
}

/** Enter sends; Shift+Enter breaks the line; Enter in the middle of an input method's composition belongs to the method. */
function isSendKey(e: KeyboardEvent): boolean {
    return e.key === "Enter" && !e.shiftKey && !e.isComposing && e.keyCode !== 229;
}

/** A repository's channel, the one System conversation with a box, takes words only: srv refuses a file there. */
function takesFiles(c: ChatConversation): boolean {
    return c.kind !== "system";
}

/** Hands pasted or dropped files to whatever fills the files slot; true when it took them. */
function offerFiles(conversation: ChatConversation, files: FileList | null | undefined): boolean {
    const list = files && takesFiles(conversation) ? Array.from(files) : [];
    return list.length > 0 && (chatSlots().onFiles?.(conversation.id, list) ?? false);
}

/** The paste and drop handlers that hand files to the files slot, for the conversation shown now. */
function fileHandlers(conversation: () => ChatConversation) {
    return {
        onPaste: (e: ClipboardEvent) => {
            if (offerFiles(conversation(), e.clipboardData?.files)) e.preventDefault();
        },
        onDrop: (e: DragEvent) => {
            if (offerFiles(conversation(), e.dataTransfer?.files)) e.preventDefault();
        },
        onDragOver: (e: DragEvent) => {
            if (takesFiles(conversation()) && chatSlots().onFiles && e.dataTransfer?.types.includes("Files")) e.preventDefault();
        },
    };
}

/** What the box is doing besides writing: replying to a message, or editing one. */
function ComposeBanner(props: { target: ComposeTarget; onCancel: () => void }): JSX.Element {
    return (
        <div class="chat-compose-banner">
            <span class="chat-compose-what">
                {props.target.mode === "edit" ? t("chat.actions.editing") : t("chat.actions.replyingTo", { name: authorLabel(props.target.message) })}
            </span>
            <span class="chat-compose-snippet">{snippetOf(props.target.message)}</span>
            <CloseButton label={t("chat.actions.cancel")} onClick={props.onCancel} />
        </div>
    );
}

/**
 * The box's text: the conversation's draft, or, while a message is being edited, that message's text (which is never kept
 * as the draft, so the draft is back when the edit is saved or dropped).
 */
function createBoxText(props: ChatComposerProps, conversationId: Accessor<string>, box: () => HTMLTextAreaElement | undefined) {
    const edited = (): ChatMessage | null => {
        const target = composeTarget(conversationId());
        return target?.mode === "edit" ? target.message : null;
    };
    const editedId = createMemo(() => edited()?.id ?? null);
    const [text, setText] = createSignal(untrack(() => edited()?.body ?? props.draft));
    // Another conversation, or an edit that starts or ends. (The id as a memo: the object is replaced as counts change.)
    createEffect(
        on(
            [conversationId, editedId],
            () => {
                setText(edited()?.body ?? props.draft);
            },
            { defer: true },
        ),
    );
    // Choosing reply or edit on a message puts the caret in the box.
    createEffect(on(() => composeTarget(conversationId())?.message.id, (id) => id && focusWhenRendered(box), { defer: true }));
    return { text, setText, editing: () => editedId() !== null };
}

/** Your newest message that can be edited, for the up arrow in an empty box. */
function lastEditable(conversation: ChatConversation): ChatMessage | undefined {
    return [...messagesOf(conversation.id)].reverse().find((m) => actionsFor(conversation, m, chatSelf()).edit);
}

/** Escape drops a reply or an edit; the up arrow in an empty box edits your last message. True when the key was one of these. */
function composeKey(e: KeyboardEvent, conversation: ChatConversation, text: string): boolean {
    const target = composeTarget(conversation.id);
    if (e.key === "Escape" && target) {
        e.stopPropagation();
        clearCompose(conversation.id);
    } else if (e.key === "ArrowUp" && !text && !target) {
        const last = lastEditable(conversation);
        if (!last) return false;
        startCompose("edit", last);
    } else return false;
    e.preventDefault();
    return true;
}

interface Sending {
    props: ChatComposerProps;
    box: () => HTMLTextAreaElement | undefined;
    text: Accessor<string>;
    setText: (value: string) => void;
    setRefused: (why: string | null) => void;
}

/** Sends what is in the box (as a reply when one is chosen), or saves the edit; a refusal keeps the text and says why. */
function createSending(s: Sending) {
    const [busy, setBusy] = createSignal(false);
    const done = () => {
        setBusy(false);
        s.box()?.focus();
    };

    async function save(message: ChatMessage): Promise<void> {
        if (busy()) return;
        setBusy(true);
        try {
            const result = await editMessage(message, s.text());
            if (result.ok === false) s.setRefused(result.refused === "empty" ? t("chat.actions.emptyEdit") : refusalText(result.refused));
            else clearCompose(message.conversation);
        } finally {
            done();
        }
    }

    async function send(): Promise<void> {
        const id = s.props.conversation.id;
        const target = composeTarget(id);
        if (target?.mode === "edit") return save(target.message);
        const value = s.text();
        if ((!value.trim() && !chatSlots().attachmentCount?.(id)) || busy()) return;
        const taken = chatSlots().takeAttachments?.(id);
        if (taken?.uploading) {
            s.setRefused(t("chat.composer.uploading"));
            return;
        }
        if (!value.trim() && !taken?.refs.length) return; // only files that failed: nothing to send
        s.setRefused(null); // an earlier "wait for the uploads" is answered by this send
        setBusy(true);
        // Cleared at once, as the message shows in the timeline; restored when the store refuses it.
        s.setText("");
        s.props.onDraft(id, "");
        clearCompose(id);
        try {
            const result = await sendMessage(id, value, target?.message.id, taken?.refs);
            if (result.ok === false) {
                taken?.restore();
                if (target) startCompose("reply", target.message);
                // The text goes back to the conversation it was written in, which may not be the one shown now.
                s.props.onDraft(id, value);
                if (s.props.conversation.id === id) {
                    s.setText(value);
                    s.setRefused(refusalText(result.refused));
                }
            }
        } finally {
            done();
        }
    }

    return { send, busy };
}

/** The box itself: it grows with the text, offers pasted and dropped files, and keeps the mention list at the caret. */
function ComposerInput(props: {
    ref: (el: HTMLTextAreaElement) => void;
    conversation: ChatConversation;
    value: string;
    mentions: ReturnType<typeof createMentionCompletion>;
    onEdit: (value: string) => void;
    onKeyDown: (e: KeyboardEvent) => void;
}): JSX.Element {
    const caretMoved = (el: HTMLTextAreaElement) => props.mentions.track(el.value, el.selectionStart);
    return (
        <TextArea
            ref={props.ref}
            class="chat-composer-input"
            rows={1}
            value={props.value}
            placeholder={t("chat.composer.placeholder", { name: props.conversation.name })}
            aria-label={t("chat.composer.aria")}
            aria-autocomplete="list"
            aria-activedescendant={props.mentions.activeId()}
            onInput={(e) => {
                props.onEdit(e.currentTarget.value);
                caretMoved(e.currentTarget);
            }}
            onClick={(e) => caretMoved(e.currentTarget)}
            onBlur={() => props.mentions.close()}
            onKeyDown={props.onKeyDown}
            {...fileHandlers(() => props.conversation)}
        />
    );
}

export function ChatComposer(props: ChatComposerProps): JSX.Element {
    let box: HTMLTextAreaElement | undefined;
    const [refused, setRefused] = createSignal<string | null>(null);
    const conversationId = createMemo(() => props.conversation.id);
    const { text, setText, editing } = createBoxText(props, conversationId, () => box);
    const { send, busy } = createSending({ props, box: () => box, text, setText, setRefused });

    function edit(value: string): void {
        setText(value);
        setRefused(null);
        if (!editing()) props.onDraft(props.conversation.id, value);
        chatSlots().onTyping?.(props.conversation.id);
    }
    const mentions = createMentionCompletion(
        () => props.conversation,
        (value, caret) => {
            edit(value);
            queueMicrotask(() => box?.setSelectionRange(caret, caret));
        },
    );
    createEffect(
        on(
            conversationId,
            () => {
                setRefused(null);
                mentions.close();
            },
            { defer: true },
        ),
    );

    function onKeyDown(e: KeyboardEvent): void {
        if (mentions.onKeyDown(e) || composeKey(e, props.conversation, text())) return;
        if (isSendKey(e)) {
            e.preventDefault();
            void send();
        }
    }

    const nothingToSend = () => !text().trim() && (editing() || !chatSlots().attachmentCount?.(props.conversation.id));

    return (
        <div class="chat-composer">
            {chatSlots().typingLine?.(props.conversation.id)}
            <RefusalNotice text={refused()} onDismiss={() => setRefused(null)} />
            <Show when={composeTarget(props.conversation.id)}>
                {(target) => <ComposeBanner target={target()} onCancel={() => clearCompose(props.conversation.id)} />}
            </Show>
            {takesFiles(props.conversation) && chatSlots().attachmentTray?.(props.conversation.id)}
            <MentionList completion={mentions} />
            <div class="chat-composer-row">
                <ComposerInput
                    ref={(el) => (box = el)}
                    conversation={props.conversation}
                    value={text()}
                    mentions={mentions}
                    onEdit={edit}
                    onKeyDown={onKeyDown}
                />
                {takesFiles(props.conversation) && chatSlots().composerExtras?.(props.conversation.id)}
                <Button tone="accent" icon={editing() ? "check" : "paper-plane"} disabled={nothingToSend() || busy()} onClick={() => send()}>
                    {editing() ? t("chat.actions.save") : t("chat.composer.send")}
                </Button>
            </div>
        </div>
    );
}
ChatComposer.displayName = "ChatComposer";
