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

    function grow(): void {
        if (!box) return;
        box.style.height = "auto";
        const line = parseFloat(getComputedStyle(box).lineHeight) || 18;
        box.style.height = `${Math.min(box.scrollHeight, line * MAX_ROWS)}px`;
    }

    function edit(value: string): void {
        setText(value);
        setRefused(null);
        props.onDraft(props.conversation.id, value);
        chatSlots().onTyping?.(props.conversation.id);
        grow();
    }

    async function send(): Promise<void> {
        const value = text();
        if (!value.trim() || busy()) return;
        setBusy(true);
        // Cleared at once, as the message shows in the timeline; restored when the store refuses it.
        const id = props.conversation.id;
        setText("");
        props.onDraft(id, "");
        grow();
        try {
            const result = await sendMessage(id, value);
            if (result.ok === false) {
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
        // Enter in the middle of an input method's composition belongs to the method, not to Send.
        if (e.key === "Enter" && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
            e.preventDefault();
            void send();
        }
    }

    function takeFiles(files: FileList | null | undefined): boolean {
        const list = files ? Array.from(files) : [];
        return list.length > 0 && (chatSlots().onFiles?.(props.conversation.id, list) ?? false);
    }

    return (
        <div class="chat-composer">
            {chatSlots().typingLine?.(props.conversation.id)}
            <Show when={refused()}>
                {(why) => (
                    <Notice tone="warning" icon="ban" onDismiss={() => setRefused(null)}>
                        {why()}
                    </Notice>
                )}
            </Show>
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
                    onPaste={(e) => {
                        if (takeFiles(e.clipboardData?.files)) e.preventDefault();
                    }}
                    onDrop={(e) => {
                        if (takeFiles(e.dataTransfer?.files)) e.preventDefault();
                    }}
                    onDragOver={(e) => {
                        if (chatSlots().onFiles && e.dataTransfer?.types.includes("Files")) e.preventDefault();
                    }}
                />
                {chatSlots().composerExtras?.(props.conversation.id)}
                <Button tone="accent" icon="paper-plane" disabled={!text().trim() || busy()} onClick={() => send()}>
                    {t("chat.composer.send")}
                </Button>
            </div>
        </div>
    );
}
ChatComposer.displayName = "ChatComposer";
