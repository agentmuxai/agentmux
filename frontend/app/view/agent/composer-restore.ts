// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Put text back into a pane's composer from outside it, after the pane took the text off the
 * conversation and then could not use it (a refused send). The composer's textarea is uncontrolled
 * and the footer unmounts on a tab switch, so there are two ways in: the mounted footer registers a
 * writer, and with none the text goes into the stored draft, which the footer reads when it mounts.
 */

import { onCleanup } from "solid-js";
import { getComposerDraft, setComposerDraft } from "./reload-persistence";

/** What is already in the composer, then the restored text after a blank line. */
export function joinDraft(current: string, restored: string): string {
    return current.trim() ? `${current.replace(/\s+$/, "")}\n\n${restored}` : restored;
}

/** `returned`: words srv gave back while the person may be typing ({@link returnToComposer}). */
type Write = (restored: string, returned?: boolean) => void;

const writers = new Map<string, Write>();
/** The look a footer that just mounted takes at the agent's stored draft, until it has the answer. */
const draftReads = new Map<string, Promise<unknown>>();

/** The mounted footer's way to add `restored` to what it holds; returns what unregisters it. */
export function registerComposerRestore(blockId: string, write: Write): () => void {
    writers.set(blockId, write);
    return () => {
        if (writers.get(blockId) === write) writers.delete(blockId);
    };
}

/**
 * For the composer's footer: accept restored text while it is mounted. `textarea` is read when text
 * arrives, and `set` writes the composer the way the footer's own programmatic edits do.
 */
export function useComposerRestore(
    blockId: string | undefined,
    textarea: () => HTMLTextAreaElement | undefined,
    set: (text: string) => void
): void {
    if (!blockId) return;
    onCleanup(
        registerComposerRestore(blockId, (restored, returned) => {
            const el = textarea();
            if (!el) return;
            if (!returned) {
                set(joinDraft(el.value, restored));
                el.focus();
                return;
            }
            if (endsWithWords(el.value, restored)) return;
            const { value, selectionStart, selectionEnd } = el;
            set(joinDraft(value, restored));
            if (value.trim()) el.setSelectionRange(selectionStart, selectionEnd);
        })
    );
}

export function restoreToComposer(blockId: string, restored: string): void {
    if (!restored) return;
    const write = writers.get(blockId);
    if (write) write(restored);
    else setComposerDraft(blockId, joinDraft(getComposerDraft(blockId) ?? "", restored));
}

/** The draft a box read when it opened can have the words already: srv writes it before it says so. */
function endsWithWords(text: string, words: string): boolean {
    return text === words || text.endsWith(`\n\n${words}`);
}

/** The footer of `blockId` reads the agent's stored draft. */
export function noteComposerDraftRead(blockId: string, read: Promise<unknown>): void {
    draftReads.set(blockId, read);
    void read.finally(() => {
        if (draftReads.get(blockId) === read) draftReads.delete(blockId);
    });
}

/** Resolves once the composer has what it reads when it opens; at once when it reads nothing. */
export async function composerDraftRead(blockId: string): Promise<void> {
    await draftReads.get(blockId);
}

/** Whether the pane has a composer open, or text of its own kept for it, which it shows in place of the agent's draft. */
export function composerHoldsItsOwn(blockId: string): boolean {
    return writers.has(blockId) || !!getComposerDraft(blockId);
}

/**
 * Give back `words` srv took out of an agent's queue. The person did not ask for it at this moment and may be typing: the
 * words go behind what is there, the cursor and the keyboard stay where they are.
 */
export function returnToComposer(blockId: string, words: string): void {
    const write = writers.get(blockId);
    if (write) return write(words, true);
    const kept = getComposerDraft(blockId) ?? "";
    if (!endsWithWords(kept, words)) setComposerDraft(blockId, joinDraft(kept, words));
}
