// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Attachments in Chat (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 3.3, 4.4): what a message shows for its
 * files, and the tray of files waiting to be sent.
 *
 * What another party sends renders inert. A raster image is drawn inline from the attachment store's own thumbnail, fetched
 * with the window's key into a blob: nothing is loaded from a remote address, and no script can run in a picture
 * (an SVG is never drawn inline). Everything else is a chip the reader can save; no file is opened by itself.
 */

import { t } from "@/app/i18n/i18n";
import { authHeaders } from "@/app/store/auth-headers";
import { useAttachmentUrl } from "@/app/view/agent/attachments/attachment-url";
import type { ChatAttachment } from "@/types/rpc/ChatAttachment";
import { getWebServerEndpoint } from "@/util/endpoints";
import { formatBytes } from "@/util/format-bytes";
import { For, Match, Show, Switch, type JSX } from "solid-js";
import type { ChatAttachmentDrafts, DraftFile } from "./chat-attachments";
import "./chat-attachments.scss";

/** The picture types drawn inline. The store decided the file is an image; this keeps the types a browser draws without script. */
const RASTER = new Set(["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp"]);

/** How an attachment is shown: a picture inline, or a chip. Only a raster image is inline. */
export function attachmentPresentation(a: Pick<ChatAttachment, "kind" | "mime">): "inline" | "chip" {
    return a.kind === "image" && RASTER.has(a.mime.toLowerCase()) ? "inline" : "chip";
}

/** Saves the stored file under its name. It is handed to the browser as bytes of no type, so it is downloaded and never opened. */
export async function saveAttachment(a: Pick<ChatAttachment, "hash" | "name">): Promise<boolean> {
    try {
        const res = await fetch(`${getWebServerEndpoint()}/api/v1/attachments/${a.hash}/original`, { headers: authHeaders() });
        if (!res.ok) return false;
        const url = URL.createObjectURL(new Blob([await res.blob()], { type: "application/octet-stream" }));
        const link = document.createElement("a");
        link.href = url;
        link.download = a.name;
        link.click();
        window.setTimeout(() => URL.revokeObjectURL(url), 10_000);
        return true;
    } catch {
        return false;
    }
}

function InlineImage(props: { attachment: ChatAttachment }): JSX.Element {
    const url = useAttachmentUrl(() => props.attachment.hash, "thumb");
    return (
        <Switch>
            <Match when={url() === null}>
                <span class="chat-attachment-gone">{t("chat.attach.gone", { name: props.attachment.name })}</span>
            </Match>
            <Match when={url()}>
                {(src) => <img class="chat-attachment-image" src={src()} alt={props.attachment.name} draggable={false} loading="lazy" />}
            </Match>
            <Match when={true}>
                <span class="chat-attachment-image chat-attachment-image--loading" aria-hidden="true" />
            </Match>
        </Switch>
    );
}

function FileChip(props: { attachment: ChatAttachment }): JSX.Element {
    return (
        <span class="chat-attachment-chip">
            <i class="fa fa-file" aria-hidden="true" />
            <span class="chat-attachment-name">{props.attachment.name}</span>
            <span class="chat-attachment-size">{formatBytes(props.attachment.size)}</span>
            <button
                type="button"
                class="chat-attachment-save"
                aria-label={t("chat.attach.save", { name: props.attachment.name })}
                title={t("chat.attach.save", { name: props.attachment.name })}
                onClick={() => void saveAttachment(props.attachment)}
            >
                <i class="fa fa-download" aria-hidden="true" />
            </button>
        </span>
    );
}

/** The files of one message, under its text. */
export function ChatMessageAttachments(props: { attachments: ChatAttachment[] | undefined }): JSX.Element {
    return (
        <Show when={props.attachments && props.attachments.length > 0}>
            <div class="chat-attachments">
                <For each={props.attachments}>
                    {(a) => (
                        <Show when={attachmentPresentation(a) === "inline"} fallback={<FileChip attachment={a} />}>
                            <InlineImage attachment={a} />
                        </Show>
                    )}
                </For>
            </div>
        </Show>
    );
}

function draftStatusText(f: DraftFile): string | null {
    if (f.status === "uploading") return t("chat.attach.uploading");
    if (f.status === "error") return f.error ? t("chat.attach.failedWhy", { why: f.error }) : t("chat.attach.failed");
    return null;
}

/** The files waiting to be sent with the next message, each with a way to take it off. */
export function ChatDraftTray(props: { conversation: string; drafts: ChatAttachmentDrafts }): JSX.Element {
    return (
        <Show when={props.drafts.count(props.conversation) > 0}>
            <div class="chat-attachments chat-attachments--draft">
                <For each={props.drafts.files(props.conversation)}>
                    {(f) => (
                        <span class="chat-attachment-chip" data-status={f.status}>
                            <i class="fa fa-paperclip" aria-hidden="true" />
                            <span class="chat-attachment-name">{f.name}</span>
                            <span class="chat-attachment-size">{formatBytes(f.size)}</span>
                            <Show when={draftStatusText(f)}>{(text) => <span class="chat-attachment-status">{text()}</span>}</Show>
                            <button
                                type="button"
                                class="chat-attachment-save"
                                aria-label={t("chat.attach.remove", { name: f.name })}
                                title={t("chat.attach.remove", { name: f.name })}
                                onClick={() => props.drafts.remove(props.conversation, f.key)}
                            >
                                <i class="fa fa-xmark" aria-hidden="true" />
                            </button>
                        </span>
                    )}
                </For>
            </div>
        </Show>
    );
}

/** The paperclip in the composer: picks files to attach. `onPick` gets them (and says what it could not take). */
export function ChatAttachButton(props: { onPick: (files: File[]) => void }): JSX.Element {
    let input: HTMLInputElement | undefined;
    return (
        <>
            <input
                ref={input}
                type="file"
                multiple
                hidden
                onChange={(e) => {
                    props.onPick(Array.from(e.currentTarget.files ?? []));
                    e.currentTarget.value = "";
                }}
            />
            <button
                type="button"
                class="chat-attach-button"
                aria-label={t("chat.attach.button")}
                title={t("chat.attach.button")}
                onClick={() => input?.click()}
            >
                <i class="fa fa-paperclip" aria-hidden="true" />
            </button>
        </>
    );
}
