// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Puts the unsaved text a reload left (editor-unsaved-text.ts) back into its tabs. */

import { canonicalizePath, dispatch, snapshot } from "@/app/store/editor-pane-state-store";
import { workspace } from "@/app/store/global";
import * as MOS from "@/app/store/mos";
import { detectLanguage } from "./editor-language";
import type { EditorViewModel } from "./editor-model";
import { UnsavedTextKeeper, type UnsavedText } from "./editor-unsaved-text";

/** The keeper of a pane's unsaved text. */
export function unsavedTextKeeper(model: EditorViewModel): UnsavedTextKeeper {
    return new UnsavedTextKeeper(model.blockId, () =>
        (snapshot(model.blockId)?.tabs ?? []).flatMap((tab): UnsavedText[] => {
            const text = tab.dirty ? model._contentByTab.get(tab.id) : undefined;
            return text === undefined ? [] : [{ path: tab.filePath, text, hash: tab.contentHash, encoding: model._encodingByTab.get(tab.id) }];
        })
    );
}

/** Whether a window tab of this window still has the pane of `blockId`. */
export function paneStillInWindow(blockId: string): boolean {
    const ws = workspace();
    const tabIds = [...(ws?.pinnedtabids ?? []), ...(ws?.tabids ?? [])];
    return tabIds.some((tabId) => MOS.getObjectValue<Tab>(MOS.makeORef("tab", tabId))?.blockids?.includes(blockId));
}

const tabOn = (blockId: string, path: string) => snapshot(blockId)?.tabs.find((tab) => tab.filePath === path);

/**
 * Each tab with kept text comes back with that text and its unsaved mark, as if its file had just been read, so nothing reads
 * the file over it. A tab opened too late to be in the pane's record is opened again. Returns the tabs whose file is still to
 * be looked at (`checkRestored`).
 */
export function restoreUnsavedText(model: EditorViewModel, left: UnsavedText[]): Set<string> {
    const { blockId } = model;
    const restored = new Set<string>();
    for (const { path, text, hash, encoding } of left) {
        if (!tabOn(blockId, path)) dispatch(blockId, { type: "OpenFile", path, language: detectLanguage(path), source: "hydrate" });
        const tab = tabOn(blockId, path);
        if (!tab) continue;
        model._contentByTab.set(tab.id, text);
        if (encoding) model._encodingByTab.set(tab.id, encoding);
        dispatch(blockId, { type: "TabContentLoaded", tabId: tab.id, contentHash: hash, source: "hydrate" });
        dispatch(blockId, { type: "MarkDirty", tabId: tab.id, source: "hydrate" });
        restored.add(tab.id);
    }
    if (restored.size > 0) model._contentVersion[1]((v) => v + 1);
    return restored;
}

/**
 * A restored tab is in front for the first time: watch its file, and ask Reload or Keep mine if it changed since the text was
 * started. Not where that would raise the macOS prompt: there a save looks first.
 */
export async function checkRestored(model: EditorViewModel, tab: { id: string; filePath: string; contentHash: string; isScratch?: boolean }): Promise<void> {
    if (await model.gate.wouldAsk(tab.filePath)) return;
    model._syncWatch(tab.id, canonicalizePath(tab.filePath));
    await model.diskConflicts.noteChange(tab);
}
