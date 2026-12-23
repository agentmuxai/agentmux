// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Unsaved Editor text is never lost without a question. Every Editor registers what it holds unsaved, and the closes that
 * would lose it (a pane, a tab of a pane, a window tab, the window) ask those Editors first, each with a panel inside its
 * own pane (editor-unsaved-panel.tsx), never a window modal. The close goes ahead only when each one says "discard".
 */

import { createSignal, type Accessor } from "solid-js";
import { registerEditorPane, snapshot } from "@/app/store/editor-pane-state-store";

/** One Editor's question before a close that would lose its unsaved text. */
export class UnsavedQuestion {
    private readonly shown = createSignal<string[] | null>(null);
    private waiting: ((discard: boolean) => void)[] = [];

    /** The files the question is about, or null while there is none. */
    readonly names: Accessor<string[] | null> = this.shown[0];

    /** Put the question up (or join the one that is up) and resolve with the answer: true discards. */
    ask(names: string[]): Promise<boolean> {
        this.shown[1](names);
        return new Promise((resolve) => this.waiting.push(resolve));
    }

    answer(discard: boolean): void {
        this.shown[1](null);
        const waiting = this.waiting;
        this.waiting = [];
        for (const resolve of waiting) resolve(discard);
    }
}

export interface UnsavedEditor {
    /** The names of the files with unsaved text, none when everything is saved. */
    names(): string[];
    question: UnsavedQuestion;
}

const editors = new Map<string, UnsavedEditor>();

/** Returns the unregister; an Editor that goes while being asked keeps the close from happening. */
export function registerUnsavedEditor(blockId: string, editor: UnsavedEditor): () => void {
    editors.set(blockId, editor);
    return () => {
        if (editors.get(blockId) !== editor) return;
        editors.delete(blockId);
        editor.question.answer(false);
    };
}

/** Register an Editor pane's slot in the tab store, and what a close that would lose its unsaved text asks. */
export function registerPaneSlot(blockId: string, question: UnsavedQuestion): () => void {
    registerEditorPane(blockId);
    return registerUnsavedEditor(blockId, { names: () => unsavedNames(blockId), question });
}

/** The names of the files this pane holds unsaved. */
function unsavedNames(blockId: string): string[] {
    const dirty = snapshot(blockId)?.tabs.filter((tab) => tab.dirty) ?? [];
    return dirty.map((tab) => tab.displayName || (tab.filePath.split(/[/\\]/).pop() ?? tab.filePath));
}

/** The blocks with unsaved text among `blockIds`, or among all the Editors in this window. */
export function unsavedBlocks(blockIds?: readonly string[]): string[] {
    return (blockIds ?? [...editors.keys()]).filter((id) => (editors.get(id)?.names().length ?? 0) > 0);
}

/**
 * Ask every Editor among `blockIds` that holds unsaved text, one at a time, showing each with `reveal` first. Resolves true
 * when the close may go ahead: nothing unsaved, or "discard" everywhere.
 */
export async function confirmClosingUnsaved(blockIds: readonly string[], reveal: (blockId: string) => Promise<unknown>): Promise<boolean> {
    for (const blockId of unsavedBlocks(blockIds)) {
        const editor = editors.get(blockId);
        if (!editor) continue;
        await reveal(blockId);
        if (!(await editor.question.ask(editor.names()))) return false;
    }
    return true;
}
