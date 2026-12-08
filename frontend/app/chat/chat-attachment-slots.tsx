// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Chat's attachments, in the places the pane leaves for them (`view/chat/chat-slots.ts`): the paperclip in the composer,
 * the tray of files waiting, what a message shows for its files, files pasted or dropped, and the files that go with a
 * send. The pane knows none of this; it asks the slots.
 */

import { t } from "@/app/i18n/i18n";
import { pushNotification } from "@/app/store/flash-notifications";
import { registerChatSlots, type ChatSlots } from "@/app/view/chat/chat-slots";
import { ChatAttachButton, ChatDraftTray, ChatMessageAttachments } from "./chat-attachment-view";
import { ChatAttachmentDrafts, MAX_FILE_BYTES, MAX_FILES, MAX_TOTAL_BYTES } from "./chat-attachments";

export const chatDrafts = new ChatAttachmentDrafts();

const MB = 1024 * 1024;

/** The words for a file that was not added. */
export function refusalText(why: "count" | "size" | "total", name: string): string {
    if (why === "count") return t("chat.attach.tooMany", { max: MAX_FILES });
    if (why === "size") return t("chat.attach.tooBig", { name, max: MAX_FILE_BYTES / MB });
    return t("chat.attach.tooMuch", { max: MAX_TOTAL_BYTES / MB });
}

/** Adds files to the unsent message of `conversation`, and says why for each one that cannot be. */
export function attachFiles(conversation: string, files: File[]): boolean {
    if (files.length === 0) return false;
    for (const { file, why } of chatDrafts.add(conversation, files)) {
        pushNotification({
            icon: "fa-paperclip",
            title: t("chat.attach.refusedTitle"),
            message: refusalText(why, file.name),
            timestamp: new Date().toISOString(),
            type: "info",
            expiration: Date.now() + 8000,
        });
    }
    return true;
}

export function chatAttachmentSlots(): ChatSlots {
    return {
        messageExtras: (message) => <ChatMessageAttachments attachments={message.attachments} />,
        composerExtras: (conversation) => <ChatAttachButton onPick={(files) => attachFiles(conversation, files)} />,
        attachmentTray: (conversation) => <ChatDraftTray conversation={conversation} drafts={chatDrafts} />,
        attachmentCount: (conversation) => chatDrafts.count(conversation),
        onFiles: attachFiles,
        takeAttachments: (conversation) => chatDrafts.take(conversation),
    };
}

/** Puts the attachment slots in the pane; returns what takes them out. */
export function startChatAttachments(): () => void {
    return registerChatSlots(chatAttachmentSlots());
}
