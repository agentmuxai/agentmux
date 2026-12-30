// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Unsaved Editor text is never lost without a question. Every Editor registers what it holds unsaved, and the closes that
 * would lose it (a pane, a tab of a pane, a window tab, the window) ask those Editors first, each with a panel inside its
 * own pane (editor-unsaved-panel.tsx), never a window modal. The close goes ahead only when each one says save or discard.
 * A pane not shown since a reload has no Editor yet, only its kept text (editor-unsaved-text.ts): showing it builds one.
 */

import { createEffect, createMemo, createRoot, createSignal, type Accessor } from "solid-js";
import { registerEditorPane, snapshot } from "@/app/store/editor-pane-state-store";
import { makeORef, reloadMuxObject } from "@/app/store/mos";
import { registerRecycleBlocker } from "@/app/store/recycle-blockers";
import { blocksWithUnsavedText, dropUnsavedText, markDiscarded } from "./editor-unsaved-text";

/** One Editor's question before a close that would lose its unsaved text. */
export class UnsavedQuestion {
    private readonly shown = createSignal<string[] | null>(null);
    private readonly busy = createSignal(false);
    private readonly why = createSignal<string | null>(null);
    private waiting: ((discard: boolean) => void)[] = [];

    /** The files the question is about, or null while there is none. */
    readonly names: Accessor<string[] | null> = this.shown[0];
    /** True while "Save and continue" writes. */
    readonly saving: Accessor<boolean> = this.busy[0];
    /** Why the last "Save and continue" left the question up. */
    readonly problem: Accessor<string | null> = this.why[0];

    /** Put the question up (or join the one that is up) and resolve with the answer: true lets the close go on. */
    ask(names: string[]): Promise<boolean> {
        this.why[1](null);
        this.shown[1](names);
        return new Promise((resolve) => this.waiting.push(resolve));
    }

    answer(goOn: boolean): void {
        this.shown[1](null);
        this.why[1](null);
        const waiting = this.waiting;
        this.waiting = [];
        for (const resolve of waiting) resolve(goOn);
    }

    /** Save, then let the close go on only if nothing is left unsaved and nobody answered meanwhile. */
    async saveThenGo(save: () => Promise<string | null>): Promise<void> {
        if (this.busy[0]()) return;
        const asked = this.waiting;
        this.why[1](null);
        this.busy[1](true);
        try {
            const problem = await save();
            if (this.waiting !== asked) return;
            if (problem === null) this.answer(true);
            else this.why[1](problem);
        } finally {
            // After the answer: while saving, the panel does not take "nothing unsaved" for a keyboard save.
            this.busy[1](false);
        }
    }
}

export interface UnsavedEditor {
    /** The names of the files with unsaved text, none when everything is saved. */
    names(): string[];
    question: UnsavedQuestion;
}

const editors = new Map<string, UnsavedEditor>();
/** How long a pane that was just shown has to build its Editor. */
const SHOWN_WITHIN_MS = 5000;

/** Returns the unregister; an Editor that goes while being asked keeps the close from happening. */
export function registerUnsavedEditor(blockId: string, editor: UnsavedEditor): () => void {
    editors.set(blockId, editor);
    return () => {
        if (editors.get(blockId) !== editor) return;
        editors.delete(blockId);
        editor.question.answer(false);
    };
}

/** Whether an Editor of this pane is there to be asked. */
export const hasUnsavedEditor = (blockId: string): boolean => editors.has(blockId);

/** Register an Editor pane's slot in the tab store, and what a close that would lose its unsaved text asks. */
export function registerPaneSlot(blockId: string, question: UnsavedQuestion): () => void {
    registerEditorPane(blockId);
    return registerUnsavedEditor(blockId, { names: () => unsavedNames(blockId), question });
}

/** The names of the files this pane holds unsaved. */
export function unsavedNames(blockId: string): string[] {
    return (snapshot(blockId)?.tabs.filter((tab) => tab.dirty) ?? []).map(tabName);
}

/** What the question calls a tab. */
export function tabName(tab: { displayName?: string; filePath: string }): string {
    return tab.displayName || (tab.filePath.split(/[/\\]/).pop() ?? tab.filePath);
}

/** The blocks with unsaved text among `blockIds`, or among all the Editors in this window. */
export function unsavedBlocks(blockIds?: readonly string[]): string[] {
    const kept = blocksWithUnsavedText();
    const all = blockIds ?? [...new Set([...editors.keys(), ...kept])];
    return all.filter((id) => (editors.has(id) ? editors.get(id)!.names().length > 0 : kept.includes(id)));
}

/** The Editor of a pane that was just shown, once it is built; undefined when none comes in time. */
async function editorShown(blockId: string): Promise<UnsavedEditor | undefined> {
    for (let waited = 0; !editors.has(blockId) && waited < SHOWN_WITHIN_MS; waited += 50) await new Promise((r) => setTimeout(r, 50));
    return editors.get(blockId);
}

/** True only when the server says the pane is not there: a read that fails for another reason says nothing about it. */
export async function paneIsGone(blockId: string): Promise<boolean> {
    const oref = makeORef("block", blockId);
    try {
        return (await reloadMuxObject<Block>(oref)) == null;
    } catch (e) {
        return e instanceof Error && e.message.includes(`not found: ${oref}`);
    }
}

/**
 * Ask every Editor among `blockIds` that holds unsaved text, one at a time, showing each with `reveal` first. Resolves true
 * when the close may go ahead: nothing unsaved, or "discard" everywhere.
 */
export async function confirmClosingUnsaved(blockIds: readonly string[], reveal: (blockId: string) => Promise<unknown>): Promise<boolean> {
    const answered: string[] = [];
    for (const blockId of unsavedBlocks(blockIds)) {
        await reveal(blockId);
        const editor = editors.get(blockId) ?? (await editorShown(blockId));
        if (!editor) {
            // Nobody to ask: the pane was not built in time, or another tab was picked meanwhile. Text kept for it goes
            // only with a pane that is not there; otherwise the close does not happen.
            if (!blocksWithUnsavedText().includes(blockId)) continue;
            if (!(await paneIsGone(blockId))) return false;
            dropUnsavedText(blockId);
            continue;
        }
        if (!(await editor.question.ask(editor.names()))) return false;
        answered.push(blockId);
    }
    // Only now: one pane's "Keep editing" keeps every pane as it was.
    answered.forEach(markDiscarded);
    answered.forEach(discardHeld);
    return true;
}

/** Typed text of a pane that is not an Editor file (a memory entry, a drone, a task half written): asked about the same. */
interface Held {
    names: Set<() => string | null>;
    /** For text kept outside its view, which taking the view down does not drop: what "Discard and continue" runs. */
    discards: Map<() => string | null, () => void>;
    question: UnsavedQuestion;
    unregister: () => void;
}

const holders = new Map<string, Held>();
const [asked, setAsked] = createSignal<ReadonlyMap<string, UnsavedQuestion>>(new Map());
const heldListeners = new Set<() => void>();
const heldChanged = () => heldListeners.forEach((listener) => listener());

/** The question of the pane `blockId`, when something of that kind is typed in it (unsaved-holders.tsx shows it). */
export const heldQuestion = (blockId: string): UnsavedQuestion | undefined => asked().get(blockId);

const namesOf = (held: Held): string[] => [...held.names].flatMap((name) => name() ?? []);

/** Whether taking the view of pane `blockId` down, as a tab's move does, would drop text typed in it. */
export function losesWithView(blockId: string): boolean {
    const held = holders.get(blockId);
    return !!held && [...held.names].some((name) => !held.discards.has(name) && name() !== null);
}

/** The person said discard: what no view takes with it is dropped here. */
function discardHeld(blockId: string): void {
    const held = holders.get(blockId);
    held?.discards.forEach((discard, name) => name() !== null && discard());
}

/**
 * Whether the pane `blockId` holds such text now: it is kept only in the view, so the view is not taken down for another
 * tab of its pane, or for a Minimize that would move it. Reactive. An Editor's text moves with it and is not counted.
 */
export function holdsTypedText(blockId: string): boolean {
    asked();
    const held = holders.get(blockId);
    return !!held && namesOf(held).length > 0;
}

/** How many such texts there are now, over all panes. */
export const unsavedHeldCount = (): number => [...holders.values()].reduce((sum, held) => sum + namesOf(held).length, 0);

// Such text lives only in the page: a reload would drop it, and the window's own idle reload has nobody there to ask.
registerRecycleBlocker(() => {
    const names = new Set([...holders.values()].flatMap(namesOf));
    return names.size > 0 ? `there are unsaved changes in ${[...names].join(", ")}` : null;
});

/** Called when one comes or goes. Returns the stop. */
export function onUnsavedHeldChanged(listener: () => void): () => void {
    heldListeners.add(listener);
    return () => void heldListeners.delete(listener);
}

/**
 * The pane `blockId` holds typed text while `name` says what it is, so it asks before it goes. `name` reads signals.
 * Returns the unregister.
 */
export function registerUnsavedHolder(blockId: string, name: () => string | null, discard?: () => void): () => void {
    let held = holders.get(blockId);
    if (!held) {
        const question = new UnsavedQuestion();
        const names = new Set<() => string | null>();
        const made: Held = { names, discards: new Map(), question, unregister: () => {} };
        made.unregister = registerUnsavedEditor(blockId, { names: () => namesOf(made), question });
        holders.set(blockId, (held = made));
        setAsked((prev) => new Map(prev).set(blockId, question));
    }
    const mine = held;
    mine.names.add(name);
    if (discard) mine.discards.set(name, discard);
    const stop = createRoot((dispose) => {
        const has = createMemo(() => name() !== null);
        createEffect(() => {
            has();
            heldChanged();
        });
        return dispose;
    });
    return () => {
        stop();
        mine.names.delete(name);
        mine.discards.delete(name);
        if (mine.names.size === 0 && holders.get(blockId) === mine) {
            mine.unregister();
            holders.delete(blockId);
            setAsked((prev) => {
                const next = new Map(prev);
                next.delete(blockId);
                return next;
            });
        }
        heldChanged();
    };
}
