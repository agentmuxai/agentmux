// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A file with unsaved edits that changed on disk meanwhile: the Editor asks Reload or Keep mine (a panel inside the
 * pane, EditorDiskConflictPanel) and a save never overwrites the other change silently.
 *
 * "Changed on disk" means the file's current content hashes differently from what the tab last loaded or saved
 * (`tab.contentHash`), so the watcher's echo of the Editor's own save, or a touch that changes nothing, is not a
 * change. Before a save, a file the tab loaded that cannot be read now (deleted, moved, grown too large) is asked about
 * too: nothing says what the save would replace. Scratch buffers have no other writer and are never checked.
 *
 * A file the watcher saw removed is marked deleted on its tab instead: the text stays, and a save writes it again. That
 * text may be the only copy, so the tab counts as unsaved until a save, or until the file is back with nothing typed.
 */

import { createSignal, type Signal } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { editorText, sha256Hex } from "./editor-hash";

/** The part of a tab the check reads. */
export interface DiskConflictTab {
    id: string;
    filePath: string;
    contentHash?: string;
    isScratch?: boolean;
    viewer?: string;
    readOnly?: boolean;
    contentLoaded?: boolean;
}

/** Whether a save of the tab writes its file: only the text viewer has a buffer, and only one that was read. */
export const canWriteBack = (tab: DiskConflictTab): boolean =>
    !tab.readOnly && (!tab.viewer || tab.viewer === "text") && tab.contentLoaded !== false;

/** What the Editor's model supplies. */
interface DiskConflictHost {
    /** The tab as it is now (a read takes time, and the tab may have been saved, changed or closed meanwhile). */
    current(tabId: string): (DiskConflictTab & { dirty?: boolean }) | undefined;
    /** The connection and block of a read for this tab (a host's file is read there). */
    on(tabId: string): { connection?: string; block_id?: string };
    /** Discard the tab's edits and show the file's current content. */
    reload(tab: DiskConflictTab): Promise<void>;
    /** Save the tab's buffer over the file, without asking again. */
    overwrite(tab: DiskConflictTab): Promise<void>;
    /** Count the tab as unsaved. */
    markUnsaved(tabId: string): void;
    /** Count it as saved again, if its text is still what was loaded. */
    markSavedIfUnchanged(tabId: string): Promise<void>;
}

export class DiskConflicts {
    private readonly flagged = createSignal<ReadonlySet<string>>(new Set());
    /** The disk version a person chose to overwrite ("Keep mine"): not asked about again until the file changes again. */
    private readonly kept = new Map<string, string>();
    /** What a tab's saves wrote since the last one confirmed: the disk may hold any of it, also when no answer came. */
    private readonly writing = new Map<string, Set<string>>();
    /** Tabs whose file is gone from disk. */
    private readonly gone = createSignal<ReadonlySet<string>>(new Set());
    /** Gone tabs that had nothing unsaved before their file was removed. */
    private readonly wasSaved = new Set<string>();
    /** Tabs whose Save is waiting on the answer. */
    private readonly saving = new Set<string>();

    constructor(private readonly host: DiskConflictHost) {}

    /** True while the tab shows the question. Reactive. */
    has(tabId: string | undefined): boolean {
        return !!tabId && this.flagged[0]().has(tabId);
    }

    /** True while the tab's file is deleted on disk. Reactive. */
    isGone(tabId: string | undefined): boolean {
        return !!tabId && this.gone[0]().has(tabId);
    }

    /** The watcher saw the tab's file removed: nothing is left to reload, so no question about it stays. */
    noteGone(tab: DiskConflictTab): void {
        if (tab.isScratch || this.isGone(tab.id)) return;
        const saved = !this.host.current(tab.id)?.dirty;
        this.forget(tab.id);
        setMember(this.gone, tab.id, true);
        if (!canWriteBack(tab)) return;
        if (saved) this.wasSaved.add(tab.id);
        this.host.markUnsaved(tab.id);
    }

    /** The watcher saw the file there again. */
    async fileReturned(tabId: string): Promise<void> {
        this.noteBack(tabId);
        if (this.wasSaved.delete(tabId)) await this.host.markSavedIfUnchanged(tabId);
    }

    /** The tab's file is there again. */
    noteBack(tabId: string): void {
        setMember(this.gone, tabId, false);
    }

    /** A save of the tab writes the text with this hash: found on disk, that is the tab's own. */
    noteWriting(tabId: string, contentHash: string): void {
        this.writing.set(tabId, (this.writing.get(tabId) ?? new Set()).add(contentHash));
    }

    /** A tab closed, or a save of it went through (the disk holds its own content): nothing more to ask about it. */
    forget(tabId: string): void {
        this.kept.delete(tabId);
        this.writing.delete(tabId);
        this.saving.delete(tabId);
        this.wasSaved.delete(tabId);
        this.setFlag(tabId, false);
        this.noteBack(tabId);
    }

    /** The watcher saw the file of a tab with unsaved edits change: ask if it really differs from what the tab started from. */
    async noteChange(tab: DiskConflictTab): Promise<void> {
        // A read that fails here is left to the next save: a file being replaced is briefly not there.
        if ((await this.diverged(tab, false)) && this.host.current(tab.id)?.dirty) this.setFlag(tab.id, true);
    }

    /**
     * Before a save writes: true to go ahead, false when the file changed under the edits (the question is shown) or the
     * save ended while the file was read (`live`): a newer one may have gone through, so nothing is asked.
     */
    async guardSave(tab: DiskConflictTab, live: () => boolean = () => true): Promise<boolean> {
        // The tab says the file is deleted: the save writes it again. Unless it is back and not yet reported.
        if (this.isGone(tab.id) && (await this.diskHash(tab)) === null) return live();
        const ask = this.has(tab.id) || (await this.diverged(tab, true));
        if (!live()) return false;
        if (ask) {
            this.saving.add(tab.id);
            this.setFlag(tab.id, true);
            return false;
        }
        return true;
    }

    /** "Keep mine": the edits stay, the disk version is not asked about again, and a save that was waiting goes ahead. */
    async keep(tab: DiskConflictTab): Promise<void> {
        this.setFlag(tab.id, false);
        // A save is waiting: it goes now, with no read first (a read can take long, and the tab in front may change).
        if (this.saving.delete(tab.id)) return this.host.overwrite(tab);
        const disk = await this.diskHash(tab);
        if (disk !== null) this.kept.set(tab.id, disk);
    }

    /** "Reload": the edits go and the file's current content shows. */
    async reload(tab: DiskConflictTab): Promise<void> {
        this.kept.delete(tab.id);
        this.writing.delete(tab.id);
        this.saving.delete(tab.id);
        this.setFlag(tab.id, false);
        await this.host.reload(tab);
    }

    private async diverged(tab: DiskConflictTab, unreadable: boolean): Promise<boolean> {
        if (tab.isScratch || !tab.contentHash) return false;
        const disk = await this.diskHash(tab);
        // Against the tab as it is after the read: a save that finished meanwhile moved its hash to what is on disk.
        const now = this.host.current(tab.id);
        if (!now) return false;
        if (disk === null) return unreadable;
        return disk !== now.contentHash && disk !== this.kept.get(tab.id) && !this.writing.get(tab.id)?.has(disk);
    }

    /** The hash of the file as it is now, or null when it cannot be read. */
    private async diskHash(tab: DiskConflictTab): Promise<string | null> {
        try {
            const result = await RpcApi.ReadEditorFileCommand(
                TabRpcClient,
                { path: tab.filePath, ...this.host.on(tab.id) },
                this.host.on(tab.id).connection ? { timeout: 180_000 } : undefined,
            );
            return await sha256Hex(editorText(result?.content));
        } catch {
            return null;
        }
    }

    private setFlag(tabId: string, on: boolean): void {
        setMember(this.flagged, tabId, on);
    }
}

/** Puts `id` in the set a signal holds, or takes it out. */
function setMember([get, set]: Signal<ReadonlySet<string>>, id: string, on: boolean): void {
    if (get().has(id) === on) return;
    const next = new Set(get());
    if (on) next.add(id);
    else next.delete(id);
    set(next);
}
