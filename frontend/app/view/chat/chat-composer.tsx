// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The composer (spec §3.3): a box that grows with the text, Enter sends, Shift+Enter breaks the line, and the draft of each
// conversation is kept (the pane keeps it in its meta). A message the store refuses (a credential in it, too long) is not
// sent and not lost: the text stays and the reason is shown under the box.

import { createEffect, createMemo, createSignal, on, Show, type JSX } from "solid-js";
import { Button, Notice, TextArea } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { CHAT_MAX_BODY, type ChatConversation } from "./chat-model";
import { chatSlots } from "./chat-slots";
import { sendMessage } from "./chat-store";

const MAX_ROWS = 8;

export interface ChatComposerProps {
    conversation: ChatConversation;
    /** The saved draft of this conversation. */
    draft: string;
    /** Keeps a draft for the conversation it was written in (not whichever is shown by the time it is kept). */
    onDraft: (conversation: string, text: string) => void;
}

/** What to tell a person about a refusal: the store's own words, except the codes the pane itself knows. */
export function refusalText(reason: string): string {
    if (reason === "too-long") return t("chat.composer.tooLong", { max: CHAT_MAX_BODY });
    if (reason === "unavailable") return t("chat.composer.unavailable");
    return t("chat.composer.refused", { reason });
}

/** Grows the box to its text, up to `MAX_ROWS` lines. */
function growBox(box: HTMLTextAreaElement | undefined): void {
    if (!box) return;
    box.style.height = "auto";
    const line = parseFloat(getComputedStyle(box).lineHeight) || 18;
    box.style.height = `${Math.min(box.scrollHeight, line * MAX_ROWS)}px`;
}

/** Why a message was not sent, under the box, until the person edits or dismisses it. */
function RefusalNotice(props: { text: string | null; onDismiss: () => void }): JSX.Element {
    return (
        <Show when={props.text}>
            {(why) => (
                <Notice tone="warning" icon="ban" onDismiss={props.onDismiss}>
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

/** Hands pasted or dropped files to whatever fills the files slot; true when it took them. */
function offerFiles(conversation: string, files: FileList | null | undefined): boolean {
    const list = files ? Array.from(files) : [];
    return list.length > 0 && (chatSlots().onFiles?.(conversation, list) ?? false);
}

/** The paste and drop handlers that hand files to the files slot, for the conversation shown now. */
function fileHandlers(conversation: () => string) {
    return {
        onPaste: (e: ClipboardEvent) => {
            if (offerFiles(conversation(), e.clipboardData?.files)) e.preventDefault();
        },
        onDrop: (e: DragEvent) => {
            if (offerFiles(conversation(), e.dataTransfer?.files)) e.preventDefault();
        },
        onDragOver: (e: DragEvent) => {
            if (chatSlots().onFiles && e.dataTransfer?.types.includes("Files")) e.preventDefault();
        },
    };
}

export function ChatComposer(props: ChatComposerProps): JSX.Element {
    let box: HTMLTextAreaElement | undefined;
    const [text, setText] = createSignal(props.draft);
    const [refused, setRefused] = createSignal<string | null>(null);
    const [busy, setBusy] = createSignal(false);

    // Another conversation: its own draft. (The id as a memo: the conversation object is replaced as counts change.)
    const conversationId = createMemo(() => props.conversation.id);
    createEffect(
        on(
            conversationId,
            () => {
                setText(props.draft);
                setRefused(null);
                queueMicrotask(grow);
            },
            { defer: true },
        ),
    );

    const grow = () => growBox(box);

    function edit(value: string): void {
        setText(value);
        setRefused(null);
        props.onDraft(props.conversation.id, value);
        chatSlots().onTyping?.(props.conversation.id);
        grow();
    }

    async function send(): Promise<void> {
        const value = text();
        const id = props.conversation.id;
        if ((!value.trim() && !chatSlots().attachmentCount?.(id)) || busy()) return;
        const taken = chatSlots().takeAttachments?.(id);
        if (taken?.uploading) {
            setRefused(t("chat.composer.uploading"));
            return;
        }
        if (!value.trim() && !taken?.refs.length) return; // only files that failed: nothing to send
        setRefused(null); // an earlier "wait for the uploads" is answered by this send
        setBusy(true);
        // Cleared at once, as the message shows in the timeline; restored when the store refuses it.
        setText("");
        props.onDraft(id, "");
        grow();
        try {
            const result = await sendMessage(id, value, undefined, taken?.refs);
            if (result.ok === false) {
                taken?.restore();
                // The text goes back to the conversation it was written in, which may not be the one shown now.
                props.onDraft(id, value);
                if (props.conversation.id === id) {
                    setText(value);
                    setRefused(refusalText(result.refused));
                    queueMicrotask(grow);
                }
            }
        } finally {
            setBusy(false);
            box?.focus();
        }
    }

    function onKeyDown(e: KeyboardEvent): void {
        if (isSendKey(e)) {
            e.preventDefault();
            void send();
        }
    }

    return (
        <div class="chat-composer">
            {chatSlots().typingLine?.(props.conversation.id)}
            <RefusalNotice text={refused()} onDismiss={() => setRefused(null)} />
            {chatSlots().attachmentTray?.(props.conversation.id)}
            <div class="chat-composer-row">
                <TextArea
                    ref={box}
                    class="chat-composer-input"
                    rows={1}
                    value={text()}
                    placeholder={t("chat.composer.placeholder", { name: props.conversation.name })}
                    aria-label={t("chat.composer.aria")}
                    onInput={(e) => edit(e.currentTarget.value)}
                    onKeyDown={onKeyDown}
                    {...fileHandlers(() => props.conversation.id)}
                />
                {chatSlots().composerExtras?.(props.conversation.id)}
                <Button tone="accent" icon="paper-plane" disabled={(!text().trim() && !chatSlots().attachmentCount?.(props.conversation.id)) || busy()} onClick={() => send()}>
                    {t("chat.composer.send")}
                </Button>
            </div>
        </div>
    );
}
ChatComposer.displayName = "ChatComposer";
