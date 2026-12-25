// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pane's recent conversation in the form the ambient digest uses
 * (`crates/srv-core/src/ambient/digest.rs`): one entry per message, tool call or
 * error, oldest first. Built from the document, which the pane has already
 * translated from its provider's stream, so the server can suggest a next
 * message for a Codex or Gemini pane as well as a Claude one. A hidden memory
 * reinjection turn never reaches the document, so it never reaches this list.
 * (`btw.ts` renders the same document for `/btw`, in a fuller, labelled form
 * meant for a model answering a question rather than for this fixed contract.)
 * docs/reports/REPORT_AMBIENT_FRAMEWORK_REASSESSMENT_2026_10_08.md section 6.5.
 */

import { isTurnNote } from "../../agent-model/cli-wrappers";
import type { DocumentNode } from "../../agent-model/types";
import { isPersonMessage } from "../../agent-model/jump-to-message";

/** More than the server keeps (14 entries, 6,000 characters): it does the final cut. */
const MAX_ENTRIES = 40;
/** The server keeps 700 characters of an entry; the tail, where a question sits. */
const MAX_ENTRY_CHARS = 1_000;

function clipTail(entry: string): string {
    if (entry.length <= MAX_ENTRY_CHARS) return entry;
    const tagEnd = entry.indexOf("] ") + 2;
    return `${entry.slice(0, tagEnd)}…${entry.slice(entry.length - (MAX_ENTRY_CHARS - tagEnd - 1))}`;
}

function entriesFor(node: DocumentNode): string[] {
    switch (node.type) {
        case "user_message":
            return node.isStartup ? [] : [`[user] ${node.message.trim()}`];
        case "agent_message":
        case "jekt_message":
            return node.direction === "incoming" ? [`[user] ${node.message.trim()}`] : [];
        case "system_note":
            // A schedule, a task, the Supervisor or an older record is an input the agent answers, as a jekt is.
            return isTurnNote(node) && node.source !== "cli" ? [`[user] ${node.text.trim()}`] : [];
        case "markdown":
            // Reasoning, live or cut off by a session end (`canceled`), is not
            // something the assistant said.
            return node.metadata?.thinking || node.metadata?.canceled ? [] : [`[assistant] ${node.content.trim()}`];
        case "tool": {
            const name = node.toolName ?? node.tool;
            return node.status === "failed" ? [`[tool] ${name}`, `[error] ${name} failed`] : [`[tool] ${name}`];
        }
        case "agent_error":
            return [`[error] ${node.message.trim()}`];
        default:
            return [];
    }
}

export function recentActivityEntries(nodes: readonly DocumentNode[]): string[] {
    const newestFirst: string[] = [];
    for (let i = nodes.length - 1; i >= 0 && newestFirst.length < MAX_ENTRIES; i--) {
        // An entry with nothing after its tag says nothing.
        const entries = entriesFor(nodes[i]).filter((e) => !e.endsWith("] "));
        newestFirst.push(...entries.reverse().map(clipTail));
    }
    return newestFirst.slice(0, MAX_ENTRIES).reverse();
}

/** The answer past this keeps both ends, more of the end: what is left open or asked sits there. */
const ANSWER_HEAD_CHARS = 400;
const ANSWER_TAIL_CHARS = 1_600;

/** Whether `node` is an input from someone or something other than the person at this pane. */
function isOtherInput(node: DocumentNode): boolean {
    if (node.type === "agent_message" || node.type === "jekt_message") return node.direction === "incoming";
    if (node.type === "user_message") return !isPersonMessage(node);
    return node.type === "system_note" && node.source !== "cli" && isTurnNote(node);
}

/**
 * What the agent answered to the person's last request: the last run of its own text after it (the narration
 * before its tools left out). Nothing when another sender's message, a schedule or a Supervisor turn came
 * after the request, as the latest answer may then be to that; nothing after an error. Never tool output.
 */
export function answerToLastRequest(nodes: readonly DocumentNode[]): string | undefined {
    let from = nodes.length - 1;
    while (from >= 0 && !isPersonMessage(nodes[from])) from--;
    if (from < 0) return undefined;
    let parts: string[] = [];
    let toolSince = false;
    for (const node of nodes.slice(from + 1)) {
        if (isOtherInput(node) || node.type === "agent_error") return undefined;
        if (node.type === "tool") toolSince = true;
        if (node.type !== "markdown" || node.metadata?.thinking || node.metadata?.canceled || !node.content.trim()) continue;
        if (toolSince) parts = [];
        toolSince = false;
        parts.push(node.content.trim());
    }
    const answer = parts.join("\n\n");
    if (answer.length <= ANSWER_HEAD_CHARS + ANSWER_TAIL_CHARS) return answer || undefined;
    return `${answer.slice(0, ANSWER_HEAD_CHARS)}…${answer.slice(-ANSWER_TAIL_CHARS)}`;
}

/** The messages of the person's own the next-prompt suggestion is built from (the server keeps the last few). */
const MAX_REQUESTS = 6;
const MAX_REQUEST_CHARS = 4_000;

/** A message past the cap keeps both ends: a long paste usually comes first and the instruction last. */
function clipRequest(message: string): string {
    if (message.length <= MAX_REQUEST_CHARS) return message;
    const half = MAX_REQUEST_CHARS / 2;
    return `${message.slice(0, half)}…${message.slice(-half)}`;
}

/**
 * What the person typed in this pane, oldest first: the only thing the composer's next-prompt suggestion is
 * built from. `recentActivityEntries` labels a jekt, a schedule, a task and a CLI note "[user]" as well,
 * because for a title they are inputs the agent answers; but they are not what the PERSON will type next,
 * and a suggestion built on them offered things nobody had asked about. Not the start-up document, not a
 * Supervisor turn, never the assistant's words. A broadcast the person typed once for several agents is
 * theirs, and arrives as a user message.
 */
export function personRequests(nodes: readonly DocumentNode[]): string[] {
    const newestFirst: string[] = [];
    for (let i = nodes.length - 1; i >= 0 && newestFirst.length < MAX_REQUESTS; i--) {
        const node = nodes[i];
        if (!isPersonMessage(node)) continue;
        const message = node.message.trim();
        if (message) newestFirst.push(clipRequest(message));
    }
    return newestFirst.reverse();
}
