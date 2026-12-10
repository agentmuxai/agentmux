// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// `@` mentions in the composer (spec §3.3). A message names whom it mentions by principal key, and srv does not read the
// text, so the pane does both halves: completing `@na` to a member's name, and turning the names written in a message into
// keys when it is sent. `@channel` stands for every person in the conversation, never an agent.

import { principalKeyOf, type ChatConversation, type ChatPrincipal } from "./chat-model";

export const CHANNEL_HANDLE = "channel";
const MAX_CANDIDATES = 8;

/** The characters that end a handle: space and punctuation. A name that has some is written without them. */
const BREAKS = "\\s@,;:!?()\\[\\]{}<>\"'";
const HANDLE_CHARS = `[^${BREAKS}]`;
const NOT_IN_A_HANDLE = new RegExp(`[${BREAKS}]+`, "g");
const AT_CARET = new RegExp(`(?:^|[\\s(])@(${HANDLE_CHARS}*)$`);

export interface MentionCandidate {
    /** What goes after the `@`. */
    handle: string;
    /** The member's name; for `@channel` the handle. */
    label: string;
    /** Null for `@channel`. */
    principal: ChatPrincipal | null;
}

/** A handle as it is compared: markdown and sentence punctuation after it is not part of it. */
const trimmed = (handle: string): string => handle.replace(/[.*_~-]+$/, "");

/**
 * How a principal is written after `@`: the name without spaces and punctuation ("O'Brien" is `@OBrien`), else the id.
 * What this answers is always read back whole by `mentionsIn`.
 */
export function handleOf(p: ChatPrincipal): string {
    return trimmed(p.name.replace(NOT_IN_A_HANDLE, "")) || p.id;
}

function others(conversation: ChatConversation, selfKey: string): ChatPrincipal[] {
    return conversation.members.map((m) => m.principal).filter((p) => principalKeyOf(p) !== selfKey);
}

/** Whom `@query` can complete to in a conversation, by name. Nobody in a system conversation. */
export function mentionCandidates(conversation: ChatConversation, selfKey: string, query: string): MentionCandidate[] {
    if (conversation.kind === "system") return [];
    const q = query.toLowerCase();
    const members = others(conversation, selfKey);
    const found: MentionCandidate[] = members
        .filter((p) => [handleOf(p), p.name, p.id].some((s) => s.toLowerCase().startsWith(q)))
        .map((p) => ({ handle: handleOf(p), label: p.name || p.id, principal: p }))
        .sort((a, b) => a.handle.localeCompare(b.handle))
        .slice(0, MAX_CANDIDATES);
    const hasPeople = conversation.kind !== "dm" && members.some((p) => p.kind === "person");
    if (hasPeople && CHANNEL_HANDLE.startsWith(q)) found.push({ handle: CHANNEL_HANDLE, label: CHANNEL_HANDLE, principal: null });
    return found;
}

/** The `@word` the caret is at the end of, or null. An `@` inside a word (an address) is not one. */
export function mentionAt(text: string, caret: number): { start: number; query: string } | null {
    const m = AT_CARET.exec(text.slice(0, caret));
    return m ? { start: caret - m[1].length - 1, query: m[1] } : null;
}

/** The text with `@query` (from `start` to the caret) replaced by the handle and a space, and where the caret goes. */
export function completeMention(text: string, start: number, caret: number, handle: string): { text: string; caret: number } {
    const inserted = `@${handle} `;
    return { text: text.slice(0, start) + inserted + text.slice(caret).replace(/^ /, ""), caret: start + inserted.length };
}

/** The keys a message mentions: each member written as `@name` or `@id` outside code, and every person for `@channel`. */
export function mentionsIn(body: string, conversation: ChatConversation, selfKey: string): string[] {
    if (conversation.kind === "system") return [];
    const prose = body.replace(/```[\s\S]*?(```|$)/g, " ").replace(/`[^`\n]*`/g, " ");
    const written = new Set<string>();
    const pattern = new RegExp(`(?:^|[\\s(\\[{"'>*_~])@(${HANDLE_CHARS}+)`, "g");
    for (let m = pattern.exec(prose); m; m = pattern.exec(prose)) written.add(trimmed(m[1]).toLowerCase());
    const everyone = conversation.kind !== "dm" && written.has(CHANNEL_HANDLE);
    return others(conversation, selfKey)
        .filter((p) => written.has(handleOf(p).toLowerCase()) || written.has(trimmed(p.id).toLowerCase()) || (everyone && p.kind === "person"))
        .map(principalKeyOf);
}
