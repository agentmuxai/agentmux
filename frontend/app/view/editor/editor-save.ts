// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Save and Save As for the Editor's text tabs. A save marks a tab saved only for the text it wrote: what a person types
 * while the write runs stays, unsaved. Kept out of editor-model.ts, which holds the tabs.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { MessageTooLargeError } from "@/app/store/message-too-large";
import { dispatch, snapshot, type EditorTab } from "@/app/store/editor-pane-state-store";
import { errorSentence } from "./editor-rename-names";
import { t } from "@/app/i18n/i18n";
import type { DiskConflicts } from "./editor-disk-conflict";
import { sha256Hex } from "./editor-hash";
import { tabName } from "./editor-unsaved";

/** What the model lends a save. */
export interface SaveHost {
    blockId: string;
    activeTab(): EditorTab | null;
    /** The tab's text as it is now. */
    text(tabId: string): string | undefined;
    on(tabId: string): { connection?: string; block_id?: string };
    encodingFor(tabId: string): { encoding?: string; bom?: string; line_ending?: string };
    decodedWithErrors(tabId: string): boolean;
    diskConflicts: DiskConflicts;
    report(action: string, e: Error): void;
    /** Show the file a Save As wrote, in the viewer its new name calls for, keeping any newer text. */
    showSaved(tabId: string, path: string): Promise<void>;
}

/** `overwrite`: the file changed on disk and the person chose to keep their edits. */
export async function saveTab(host: SaveHost, opts?: { overwrite?: boolean }): Promise<void> {
    const tab = host.activeTab();
    if (!tab || tab.readOnly) return;
    // Only the text viewer has a buffer: never write an image's tab.
    if (tab.viewer && tab.viewer !== "text") return;
    // A tab whose file was not read (still loading, or the read failed) has no text: saving would empty the file.
    if (!tab.contentLoaded || host.text(tab.id) === undefined) {
        host.report("Save", new Error(t("editorModel.saveNotLoaded")));
        return;
    }
    if (!opts?.overwrite && !(await host.diskConflicts.guardSave(tab))) return;

    // Refuse to save a file that decoded with replacement characters
    // (likely the wrong encoding) — re-encoding the lossy buffer would
    // overwrite the original bytes (silent data loss), and is the symmetric
    // counterpart to the encode-side lossy-write refusal. Recovery is
    // Reopen-with-Encoding (Phase 3 of SPEC_EDITOR_FILE_ENCODINGS).
    if (host.decodedWithErrors(tab.id)) {
        fail(host, tab.id, t("editorModel.saveBlocked"));
        return;
    }

    const content = host.text(tab.id) ?? "";

    try {
        await RpcApi.WriteEditorFileCommand(
            TabRpcClient,
            { path: tab.filePath, content, ...host.encodingFor(tab.id), ...host.on(tab.id) },
            host.on(tab.id).connection ? { timeout: 180_000 } : undefined
        );
        if (host.text(tab.id) === content) dispatch(host.blockId, { type: "ClearDirty", tabId: tab.id, source: "system" });
        host.diskConflicts.forget(tab.id); // the disk holds what this tab just wrote
        await recordHash(host, tab, content);
    } catch (e: unknown) {
        const tooLarge = String(e instanceof Error ? e.message : e).includes(MessageTooLargeError);
        // Without the command's name the server puts in front: it means nothing to the person.
        const message = errorSentence(e);
        fail(host, tab.id, tooLarge ? t("editorModel.saveTooLarge") : t("editorModel.saveFailed", { message }));
    }
}

/**
 * Save every tab with unsaved text. Resolves null when none is left, else why the first one left is not saved, with that tab
 * in front. An untitled tab is left: writing its scratch file does not keep it, Save As does.
 */
export async function saveUnsavedTabs(host: SaveHost, show: (tabId: string) => void): Promise<string | null> {
    const unsaved = () => snapshot(host.blockId)?.tabs.filter((tab) => tab.dirty) ?? [];
    for (const tab of unsaved()) {
        if (!tab.isScratch) await saveTab({ ...host, activeTab: () => tab });
    }
    const left = unsaved()[0];
    if (!left) return null;
    show(left.id);
    const name = tabName(left);
    if (left.isScratch) return t("editor.unsavedClose.needsName", { name });
    if (host.diskConflicts.has(left.id)) return t("editor.unsavedClose.changedOnDisk", { name });
    return t("editor.unsavedClose.notSaved", { name, reason: left.loadError ?? "" }).trim();
}

/**
 * Promote the Untitled tab `tabId` (default: the one in front) to a real path. Answers why it failed, or null. A tab
 * asked about by id that isn't an Untitled one any more is a failure: its name box would else close as if saved.
 */
export async function saveScratchAs(host: SaveHost, destPath: string, report: boolean, tabId?: string): Promise<string | null> {
    const tab = tabId ? snapshot(host.blockId)?.tabs.find((open) => open.id === tabId) : host.activeTab();
    if (!tab?.isScratch || !tab.scratchId) return tabId ? t("editorModel.notUntitled") : null;
    try {
        // Flush the live in-memory buffer to the scratch file on disk first.
        // MoveScratchFileCommand copies from disk, so without this step any
        // edits typed since the last auto-save would be silently discarded.
        const written = host.text(tab.id);
        if (written !== undefined) {
            await RpcApi.WriteEditorFileCommand(TabRpcClient, {
                path: tab.filePath,
                content: written,
                ...host.encodingFor(tab.id),
            });
        }
        const result = await RpcApi.MoveScratchFileCommand(TabRpcClient, {
            scratch_id: tab.scratchId,
            destination_path: destPath,
        });
        dispatch(host.blockId, { type: "PromoteScratch", tabId: tab.id, newPath: result.file_path, source: "user" });
        if (written !== undefined) await recordHash(host, tab, written);
        // Typed while the write or the move ran: not in the new file yet.
        if (host.text(tab.id) !== written) dispatch(host.blockId, { type: "MarkDirty", tabId: tab.id, source: "system" });
        await host.showSaved(tab.id, result.file_path);
        return null;
    } catch (e: unknown) {
        const message = errorSentence(e);
        if (report) fail(host, tab.id, t("editorModel.saveAsFailed", { message }));
        return message;
    }
}

/** The tab's file now holds `content`: what the next check compares the disk with. */
async function recordHash(host: SaveHost, tab: EditorTab, content: string): Promise<void> {
    const contentHash = await sha256Hex(content);
    const readOnly = snapshot(host.blockId)?.tabs.find((t) => t.id === tab.id)?.readOnly ?? tab.readOnly;
    dispatch(host.blockId, { type: "TabContentLoaded", tabId: tab.id, contentHash, readOnly, source: "system" });
}

function fail(host: SaveHost, tabId: string, error: string): void {
    dispatch(host.blockId, { type: "TabContentLoadFailed", tabId, error, source: "system" });
}
