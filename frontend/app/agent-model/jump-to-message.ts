// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Jumping between the person's own messages in an agent pane
 * (docs/specs/SPEC_AGENT_PANE_JUMP_TO_LAST_MESSAGE_2026_12_19.md).
 *
 * The pure parts live here: which rows are the person's own messages, the cursor that walks them
 * without wrapping, and whether the composer's Alt+Up/Down belongs to text editing. The scroll jump
 * itself is usePaneInput + AgentDocumentVirtualList (top alignment in jump-settler).
 */

import type { DocumentNode, UserMessageNode } from "./types";

/** One of the person's own messages: not start-up, system, or Supervisor content. */
export function isPersonMessage(node: DocumentNode): node is UserMessageNode {
    return node.type === "user_message" && !node.isStartup && !node.system && !node.supervisor;
}

/**
 * A row Up stops at: the person's own message, or an "Earlier message", a record written before
 * messages were signed, which is how the person's older words are shown.
 */
export function isJumpTarget(node: DocumentNode): boolean {
    return isPersonMessage(node) || (node.type === "system_note" && node.source === "earlier");
}

/** Where the unbroken end of the document starts: after the last gap left by turns that rolled off. */
function afterLastGap(nodes: readonly DocumentNode[]): number {
    for (let i = nodes.length - 1; i >= 0; i--) {
        const node = nodes[i];
        if (node.type === "history_link" && node.gap) return i + 1;
    }
    return 0;
}

export function hasGap(nodes: readonly DocumentNode[]): boolean {
    return afterLastGap(nodes) > 0;
}

/** The messages the pane can walk, in document order: none from before a gap, which would skip what is missing there. */
export function personMessages(nodes: readonly DocumentNode[]): DocumentNode[] {
    return nodes.slice(afterLastGap(nodes)).filter(isJumpTarget);
}

/** The transcript line an id was built from (`user_<gen>_L<line>_<n>`), or null for a counter id. */
export function transcriptLineOf(id: string): number | null {
    const match = /_L(\d+)_\d+$/.exec(id);
    return match ? Number(match[1]) : null;
}

/** A message's own time and its transcript line's are this close: further apart, the same words were said again. */
const SAME_MESSAGE_MS = 60_000;

/**
 * The one of `messages` that `message`, from another view of the same conversation, is: on the same transcript line, or,
 * for one that has no line yet (sent since the pane opened), the same words at the same time.
 */
export function sameMessage(messages: readonly DocumentNode[], message: DocumentNode): DocumentNode | undefined {
    const line = transcriptLineOf(message.id);
    const onLine = line === null ? undefined : messages.find((m) => m.id === message.id) ?? messages.find((m) => transcriptLineOf(m.id) === line);
    if (onLine) return onLine;
    const words = wordsOf(message);
    const at = timeOf(message);
    if (!at) return undefined;
    const away = (m: DocumentNode): number => Math.abs((timeOf(m) ?? 0) - at);
    return messages
        .filter((m) => transcriptLineOf(m.id) === null && wordsOf(m) === words && away(m) <= SAME_MESSAGE_MS)
        .sort((a, b) => away(a) - away(b))[0];
}

const timeOf = (node: DocumentNode): number | undefined => (node as { timestamp?: number }).timestamp;
const wordsOf = (node: DocumentNode): string => ((node as { message?: string }).message ?? "").trim();

/**
 * Where the walkable messages stop, as a position to ask History for "the message before this". The
 * oldest of them, else the first row that knows its line; a time, just before it, when no line is known.
 */
export function earlierPosition(nodes: readonly DocumentNode[]): { at_line?: number; at_ms?: number } | null {
    const loaded = nodes.slice(afterLastGap(nodes));
    const anchor = loaded.find(isJumpTarget) ?? loaded.find((n) => transcriptLineOf(n.id) !== null);
    if (!anchor) return null;
    const line = transcriptLineOf(anchor.id);
    if (line !== null) return { at_line: line };
    const at = (anchor as { timestamp?: number }).timestamp;
    return at ? { at_ms: at - 1 } : null;
}

/** The jump cursor: the row currently held, and the newest person message the cursor was synced to. */
export interface JumpState {
    cursor: string | null;
    newest: string | null;
}

export function initialJumpState(): JumpState {
    return { cursor: null, newest: null };
}

/**
 * Keep the cursor in step with the loaded document. The cursor is the marked message (the yellow
 * border). With no mark yet, a newer person message, or a target that has rolled out of the loaded
 * slice, the mark is the newest person message. An empty list clears it.
 */
export function syncJumpState(state: JumpState, messages: readonly { id: string }[]): JumpState {
    const newest = messages.length > 0 ? messages[messages.length - 1].id : null;
    if (newest === null) return { cursor: null, newest: null };
    const held = state.cursor !== null && messages.some((m) => m.id === state.cursor);
    if (newest !== state.newest || !held) return { cursor: newest, newest };
    return state;
}

/**
 * One Up/previous or Down/next press. The newest message starts marked, so Up steps to the one
 * before it (Up never re-selects the message already marked). Up at the oldest stays. Down from
 * the newest goes to the bottom and clears the cursor; the caller puts the mark back on the newest.
 * With no person message both directions are a no-op.
 */
export function stepJump(
    state: JumpState,
    messages: readonly { id: string }[],
    direction: "previous" | "next"
): { state: JumpState; target: string | null; bottom: boolean } {
    const synced = syncJumpState(state, messages);
    if (messages.length === 0) return { state: synced, target: null, bottom: false };
    const index = messages.findIndex((m) => m.id === synced.cursor);
    if (direction === "previous") {
        if (index <= 0) return { state: synced, target: null, bottom: false };
        const id = messages[index - 1].id;
        return { state: { ...synced, cursor: id }, target: id, bottom: false };
    }
    if (index < 0 || index >= messages.length - 1) {
        return { state: { ...synced, cursor: null }, target: null, bottom: true };
    }
    const id = messages[index + 1].id;
    return { state: { ...synced, cursor: id }, target: id, bottom: false };
}

/**
 * Whether the composer's Alt+Up (previous) and Alt+Down (next) can act on the message list:
 * an empty draft, or a collapsed caret on the first logical line (Up) / last logical line (Down).
 * A selection or a caret in the middle of a multi-line draft keeps the keys for text editing, so
 * macOS Option+Up/Down still moves by paragraph and a single-line draft counts for both.
 */
export function composerJumpAllowance(input: {
    value: string;
    selectionStart: number;
    selectionEnd: number;
}): { previous: boolean; next: boolean } {
    if (input.value.length === 0) return { previous: true, next: true };
    if (input.selectionStart !== input.selectionEnd) return { previous: false, next: false };
    const caret = input.selectionStart;
    return {
        previous: !input.value.slice(0, caret).includes("\n"),
        next: !input.value.slice(caret).includes("\n"),
    };
}

/**
 * The two agent-pane key-context flags: in the transcript (or any non-text control of the focused
 * agent pane) both keys work; in the message composer only where composerJumpAllowance says; in
 * any other text field, a terminal, another view, or while the slash picker/autocomplete is open
 * the keys stay with the field.
 */
export function agentMessageJumpFlags(p: {
    viewType: string;
    active: Element | null;
    terminalFocus: boolean;
    textInputFocus: boolean;
}): { up: boolean; down: boolean } {
    if (p.viewType !== "agent" || p.terminalFocus) return { up: false, down: false };
    if (!p.textInputFocus) return { up: true, down: true };
    if (!(p.active instanceof HTMLTextAreaElement) || !p.active.classList.contains("agent-input")) {
        return { up: false, down: false };
    }
    if (p.active.closest(".agent-composer-region")?.querySelector(".slash-autocomplete, .slash-picker")) {
        return { up: false, down: false };
    }
    const allowance = composerJumpAllowance(p.active);
    return { up: allowance.previous, down: allowance.next };
}
