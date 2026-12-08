// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The files attached to a Chat message that is not sent yet (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 3.3,
 * 4.4): each is uploaded to the attachment store the agent pane uses (`POST /api/v1/attachments/upload`), and the message
 * then names it by the hash the store gives back. srv checks the names again when the message is posted and takes the
 * size, type and image-or-not from the store, never from here (`chat/attachments.rs`).
 *
 * The limits are the jekt file limits for a message on this computer: ten files, 100 MB for each, 200 MB in all. They
 * are checked here only to say no before a long upload; srv holds them.
 */

import { uploadFile } from "@/app/view/agent/attachments/attachment-draft";
import type { ChatAttachmentRef } from "@/types/rpc/ChatAttachmentRef";
import { createSignal } from "solid-js";

export const MAX_FILES = 10;
export const MAX_FILE_BYTES = 100 * 1024 * 1024;
export const MAX_TOTAL_BYTES = 200 * 1024 * 1024;

export type DraftStatus = "uploading" | "ready" | "error";

export interface DraftFile {
    key: string;
    name: string;
    size: number;
    status: DraftStatus;
    /** The attachment store's id, once it has the file. */
    hash?: string;
    /** Why it was not attached (shown on its chip). */
    error?: string;
}

/** What the composer takes when the person sends. */
export interface TakenAttachments {
    refs: ChatAttachmentRef[];
    /** A file is still uploading: nothing was taken, and the send waits. */
    uploading: boolean;
    /** Puts what was taken back (the message was refused). */
    restore: () => void;
}

/** A pasted bitmap has no name of its own. */
export function nameOf(file: File): string {
    return file.name.trim() || "Pasted file";
}

/** Why `file` cannot be added to a draft that holds `have`, or null. A code the view words: `count`, `size`, `total`. */
export function refusalOf(file: File, have: DraftFile[]): "count" | "size" | "total" | null {
    if (have.length >= MAX_FILES) return "count";
    if (file.size > MAX_FILE_BYTES) return "size";
    if (have.reduce((sum, f) => sum + f.size, 0) + file.size > MAX_TOTAL_BYTES) return "total";
    return null;
}

export type UploadFn = (file: File, name: string) => Promise<{ id: string }>;

export class ChatAttachmentDrafts {
    private readonly drafts = createSignal<Record<string, DraftFile[]>>({});
    private seq = 0;

    constructor(private readonly upload: UploadFn = uploadFile) {}

    /** The files of `conversation`'s unsent message. Reactive. */
    files = (conversation: string): DraftFile[] => this.drafts[0]()[conversation] ?? [];

    /** How many files the unsent message holds, ready or not. Reactive. */
    count = (conversation: string): number => this.files(conversation).length;

    /** Adds `files`; a file that cannot be added is returned with why. Each upload runs on its own. */
    add(conversation: string, files: File[]): { file: File; why: "count" | "size" | "total" }[] {
        const refused: { file: File; why: "count" | "size" | "total" }[] = [];
        for (const file of files) {
            const why = refusalOf(file, this.files(conversation));
            if (why) {
                refused.push({ file, why });
                continue;
            }
            const draft: DraftFile = { key: `f${Date.now().toString(36)}-${this.seq++}`, name: nameOf(file), size: file.size, status: "uploading" };
            this.put(conversation, (list) => [...list, draft]);
            void this.upload(file, draft.name).then(
                (info) => this.patch(conversation, draft.key, { status: "ready", hash: info.id }),
                (e) => this.patch(conversation, draft.key, { status: "error", error: e instanceof Error ? e.message : String(e) }),
            );
        }
        return refused;
    }

    remove(conversation: string, key: string): void {
        this.put(conversation, (list) => list.filter((f) => f.key !== key));
    }

    /** The files to send with the message, which leave the draft. While one is uploading nothing is taken. A file that
     *  failed is not sent (its chip stays, to remove). */
    take(conversation: string): TakenAttachments {
        const list = this.files(conversation);
        if (list.some((f) => f.status === "uploading")) return { refs: [], uploading: true, restore: () => {} };
        const ready = list.filter((f) => f.status === "ready" && f.hash);
        const keys = new Set(ready.map((f) => f.key));
        this.put(conversation, (all) => all.filter((f) => !keys.has(f.key)));
        return {
            refs: ready.map((f) => ({ hash: f.hash as string, name: f.name })),
            uploading: false,
            restore: () => this.put(conversation, (all) => [...ready, ...all]),
        };
    }

    private put(conversation: string, change: (list: DraftFile[]) => DraftFile[]): void {
        this.drafts[1]((all) => ({ ...all, [conversation]: change(all[conversation] ?? []) }));
    }

    private patch(conversation: string, key: string, change: Partial<DraftFile>): void {
        this.put(conversation, (list) => list.map((f) => (f.key === key ? { ...f, ...change } : f)));
    }
}
