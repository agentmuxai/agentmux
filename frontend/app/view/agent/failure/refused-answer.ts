// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The answers a pane sent as a note, because the question itself could no longer be answered (hooks/useAgentQuestions.ts).
 * When srv refuses the note, its question comes back with the answer still filled in. The refused note stays kept with the
 * pane's other refused messages (refused-send.ts): a Retry, Move here or a sign-in still sends it, and the question then
 * reads as answered again.
 */

import type { AskUserQuestionAnswer } from "../../../agent-model/types";

export interface AnswerNote {
    toolUseId: string;
    /** The note as it is sent. */
    text: string;
    /** What was picked and typed, one entry per question. */
    answers: AskUserQuestionAnswer[];
    /** Shows the question open again (`false`), or answered (`true`). */
    show: (answered: boolean) => void;
}

/** Each pane's notes, by block, the newest first (a later question's note can read the same), until their question is answered or declined anew. Outlives an unmount (a tab switch), not a reload. */
const notes = new Map<string, AnswerNote[]>();
/** The answers to fill in again, by block and tool use id. */
const givenBack = new Map<string, AskUserQuestionAnswer[]>();

const keyOf = (blockId: string, toolUseId: string) => `${blockId}:${toolUseId}`;
const noteOf = (blockId: string, text: string) => notes.get(blockId)?.find((n) => n.text === text);

function without(blockId: string, gone: (n: AnswerNote) => boolean): void {
    const left = (notes.get(blockId) ?? []).filter((n) => !gone(n));
    if (left.length > 0) notes.set(blockId, left);
    else notes.delete(blockId);
}

export function rememberAnswerNote(blockId: string, note: AnswerNote): void {
    notes.set(blockId, [note, ...(notes.get(blockId) ?? [])]);
}

/** Whether `text` is an answer's note. */
export function isAnswerNote(blockId: string, text: string): boolean {
    return noteOf(blockId, text) !== undefined;
}

/** srv refused the note: its question is open again, with the answer filled in. */
export function answerNoteRefused(blockId: string, text: string): void {
    const note = noteOf(blockId, text);
    if (!note) return;
    fillInAgain(blockId, note.toolUseId, note.answers);
    note.show(false);
}

/** The refused note goes out again. */
export function answerNoteSentAgain(blockId: string, text: string): void {
    noteOf(blockId, text)?.show(true);
}

/** The person answers or declines the question anew: its earlier answer is over. Returns the texts of its notes. */
export function dropEarlierAnswer(blockId: string, toolUseId: string): string[] {
    const texts = (notes.get(blockId) ?? []).filter((n) => n.toolUseId === toolUseId).map((n) => n.text);
    without(blockId, (n) => n.toolUseId === toolUseId);
    givenBack.delete(keyOf(blockId, toolUseId));
    return texts;
}

/** The question comes back: `answers` is what its panel starts with. Call before the question shows again. */
export function fillInAgain(blockId: string, toolUseId: string, answers: AskUserQuestionAnswer[]): void {
    givenBack.set(keyOf(blockId, toolUseId), answers);
}

/** What to fill in for a question that came back, one entry per question. */
export function answerToFillIn(blockId: string | undefined, toolUseId: string): AskUserQuestionAnswer[] | undefined {
    return blockId === undefined ? undefined : givenBack.get(keyOf(blockId, toolUseId));
}

export function resetRefusedAnswersForTests(): void {
    notes.clear();
    givenBack.clear();
}
