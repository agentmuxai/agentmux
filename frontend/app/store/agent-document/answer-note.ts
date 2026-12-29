// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The note AgentMux sends for an answer or a decline that the question itself could not be given
 * (hooks/useAgentQuestions.ts): how each one starts, and how to know its row again. A question with no result of its own
 * has nothing else in history to say it was answered.
 */

import type { DocumentNode } from "../../agent-model/types";

export const ANSWER_NOTE_STARTS = {
    typed: "The person answered your question",
    picked: "The person picked from the options you offered",
    timedOut: "Nobody answered your question",
    partly: "The person answered part of your question and a default was used for the rest",
} as const;

/** The decline, worded as srv words its own (ASK_USER_QUESTION_DENY_MESSAGE): see useAgentQuestions.ts. */
export const DECLINE_NOTE = "The user declined to answer this question.";

/** How srv's own redelivery starts, when the agent did not move on the answer it was given: build_answer_resume_message and
 *  build_deny_resume_message in crates/srv-core/src/backend/blockcontroller/persistent/mod.rs. Keep in step with them. */
const SRV_NOTE_STARTS = ["Your earlier question was answered", "Your earlier question was declined"];

const STARTS: readonly string[] = [...Object.values(ANSWER_NOTE_STARTS), DECLINE_NOTE, ...SRV_NOTE_STARTS];

/** Whether `n` is one of those notes. Read back from history it is a system note; in the window that sent it, AgentMux's own
 *  message. Words the person typed are never taken for it. */
export function isAnswerNoteRow(n: DocumentNode): boolean {
    let text: string;
    if (n.type === "system_note") text = n.text;
    else if (n.type === "user_message" && n.system) text = n.message;
    else return false;
    const bare = text.replace(/^\[AgentMux\] /, "");
    return STARTS.some((start) => bare.startsWith(start));
}
