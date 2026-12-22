// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Each window says on its own window record how many Editor files it holds unsaved: the text lives only in its page, so
 * another window that is about to remove it reads this first (window-close.ts). A record with no count means "not known".
 * Text a reload kept for a pane not shown since counts too: that pane has no Editor to say so yet.
 */

import { makeORef } from "@/app/store/mos";
import { ObjectService } from "@/app/store/services";
import { onEditorSlotsChanged, snapshot, unsavedFileCount } from "@/app/store/editor-pane-state-store";
import { keptWithoutEditor } from "./editor-unsaved-text";

export const UNSAVED_FILES_META = "window:unsavedfiles";
const RETRY_MS = 2000;

/** Publish for the window `windowId` from now on. Returns the stop. */
export function publishUnsavedFiles(windowId: string): () => void {
    let written: number | null = null;
    let queue: Promise<void> = Promise.resolve();
    let retry: ReturnType<typeof setTimeout> | undefined;
    // One write at a time, each with the count as it is when its turn comes.
    const write = async (): Promise<void> => {
        const count = unsavedFileCount() + keptWithoutEditor((blockId) => snapshot(blockId) !== null);
        if (count === written) return;
        try {
            await ObjectService.UpdateObjectMeta(makeORef("window", windowId), { [UNSAVED_FILES_META]: count } as MetaType);
            written = count;
        } catch (e) {
            console.warn("[editor-unsaved] couldn't say how many files are unsaved", e);
            written = null;
            clearTimeout(retry);
            retry = setTimeout(publish, RETRY_MS);
        }
    };
    const publish = (): void => {
        queue = queue.then(write);
    };
    const stop = onEditorSlotsChanged(publish);
    publish();
    return () => {
        stop();
        clearTimeout(retry);
    };
}
