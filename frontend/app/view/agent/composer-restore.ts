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

/** Whether `draft` has `words` as whole paragraphs: "no" is not in one that holds "not yet". */
export function holdsWords(draft: string, words: string): boolean {
    return `\n\n${draft}\n\n`.includes(`\n\n${words}\n\n`);
}

/** `returned`: words srv gave back while the person may be typing ({@link returnToComposer}). */
type Write = (restored: string, returned?: boolean) => void;

/** The agent's stored draft as srv had it, in Unix ms. */
interface StoredDraft {
    text: string;
    savedAt: number;
}

const writers = new Map<string, Write>();
/** The look a footer that just mounted takes at the agent's stored draft, until it has the answer. */
const draftReads = new Map<string, Promise<unknown>>();
/** The agent's stored draft that the composer of a pane took when it last opened with one. */
const openedWith = new Map<string, StoredDraft>();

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
                // Typed again while it was kept: once is enough.
                if (el.value.trim() !== restored.trim()) set(joinDraft(el.value, restored));
                el.focus();
                return;
            }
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

/** The composer of `blockId` opened with `draft`, the agent's stored one. */
export function noteComposerOpenedWith(blockId: string, draft: StoredDraft): void {
    openedWith.set(blockId, draft);
}

/**
 * Whether the composer took `words` from the agent's stored draft when it opened: srv puts them there, at `savedAt`, before
 * it says that they came back. The same words in the box without that are the person's own, and another message.
 */
function tookFromDraft(blockId: string, words: string, savedAt: number | undefined): boolean {
    const draft = openedWith.get(blockId);
    if (!draft || savedAt == null || draft.savedAt < savedAt) return false;
    return holdsWords(draft.text, words);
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
 * words go behind what is there, the cursor and the keyboard stay where they are. `savedAt`: when srv put them in the
 * agent's stored draft, which a composer that opened after that has read.
 */
export function returnToComposer(blockId: string, words: string, savedAt?: number): void {
    if (tookFromDraft(blockId, words, savedAt)) return;
    const write = writers.get(blockId);
    if (write) write(words, true);
    else setComposerDraft(blockId, joinDraft(getComposerDraft(blockId) ?? "", words));
}
