// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Each window says on its own window record how many Editor files it holds unsaved: the text lives only in its page, so
 * another window that is about to remove it reads this first (window-close.ts). A record with no count means "not known".
 * It says which panes hold it too, so an agent's move or close of one of them is refused (srv `unsaved_editor.rs`).
 * Text a reload kept for a pane not shown since counts too: that pane has no Editor to say so yet.
 */

import { makeORef } from "@/app/store/mos";
import { ObjectService } from "@/app/store/services";
import { onEditorSlotsChanged, snapshot, unsavedFileCount } from "@/app/store/editor-pane-state-store";
import { onUnsavedHeldChanged, paneIsGone, unsavedBlocks, unsavedHeldCount } from "./editor-unsaved";
import { blocksWithUnsavedText, dropUnsavedText, keptWithoutEditor } from "./editor-unsaved-text";

export const UNSAVED_FILES_META = "window:unsavedfiles";
const UNSAVED_PANES_META = "window:unsavedpanes";
const RETRY_MS = 2000;
/** While text is kept for a pane with no Editor, how often to look whether that pane is still there. */
const RECHECK_MS = 10_000;

/** Publish for the window `windowId` from now on. Returns the stop. */
export function publishUnsavedFiles(windowId: string): () => void {
    let written: string | null = null;
    let queue: Promise<void> = Promise.resolve();
    let retry: ReturnType<typeof setTimeout> | undefined;
    let recheck: ReturnType<typeof setTimeout> | undefined;
    const hasEditor = (blockId: string): boolean => snapshot(blockId) !== null;
    // One write at a time, each with the count as it is when its turn comes.
    const write = async (): Promise<void> => {
        // A pane an agent or another window closed before it was shown again: nothing else forgets its text.
        for (const blockId of blocksWithUnsavedText()) if (!hasEditor(blockId) && (await paneIsGone(blockId))) dropUnsavedText(blockId);
        const kept = keptWithoutEditor(hasEditor);
        clearTimeout(recheck);
        if (kept > 0) recheck = setTimeout(publish, RECHECK_MS);
        const count = unsavedFileCount() + kept + unsavedHeldCount();
        const panes = unsavedBlocks().sort();
        const said = JSON.stringify([count, panes]);
        if (said === written) return;
        try {
            const meta = { [UNSAVED_FILES_META]: count, [UNSAVED_PANES_META]: panes };
            await ObjectService.UpdateObjectMeta(makeORef("window", windowId), meta as MetaType);
            written = said;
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
    const stopSlots = onEditorSlotsChanged(publish);
    const stopHeld = onUnsavedHeldChanged(publish);
    publish();
    return () => {
        stopSlots();
        stopHeld();
        clearTimeout(retry);
        clearTimeout(recheck);
    };
}
