// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The answers and declines a pane sent as a note, because the question itself could no longer be answered
 * (hooks/useAgentQuestions.ts). Each note carries its question's tool use id through the send (`answerFor`), so two that
 * read the same are told apart. When srv refuses one, its question comes back, an answer still filled in. The refused
 * note stays kept with the pane's other refused messages (refused-send.ts): a Retry, Move here or a sign-in still sends
 * it, and the question then reads as answered or declined again.
 */

import type { AskUserQuestionAnswer } from "../../../agent-model/types";

export interface AnswerNote {
    toolUseId: string;
    /** What was picked and typed, one entry per question; none for a decline. */
    answers?: AskUserQuestionAnswer[];
    /** Shows the question open again (`false`), or answered or declined (`true`). */
    show: (answered: boolean) => void;
}

/** Each pane's notes, by block and tool use id, until their question is answered or declined anew. Outlives an unmount (a tab switch), not a reload. */
const notes = new Map<string, AnswerNote>();
/** The answers to fill in again, by block and tool use id. */
const givenBack = new Map<string, AskUserQuestionAnswer[]>();

const keyOf = (blockId: string, toolUseId: string) => `${blockId}:${toolUseId}`;

export function rememberAnswerNote(blockId: string, note: AnswerNote): void {
    notes.set(keyOf(blockId, note.toolUseId), note);
}

/** srv refused the note, or nobody knows whether it came: its question is open again, with any answer filled in. */
export function answerNoteRefused(blockId: string, toolUseId: string): void {
    const note = notes.get(keyOf(blockId, toolUseId));
    if (!note) return;
    if (note.answers) fillInAgain(blockId, toolUseId, note.answers);
    note.show(false);
}

/** The refused note goes out again. */
export function answerNoteSentAgain(blockId: string, toolUseId: string): void {
    notes.get(keyOf(blockId, toolUseId))?.show(true);
}

/** The person answers or declines the question anew: its earlier note is over. */
export function dropEarlierAnswer(blockId: string, toolUseId: string): void {
    notes.delete(keyOf(blockId, toolUseId));
    givenBack.delete(keyOf(blockId, toolUseId));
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
