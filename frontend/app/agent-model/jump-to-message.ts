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

/** The person's own messages in document order. */
export function personMessages(nodes: readonly DocumentNode[]): UserMessageNode[] {
    return nodes.filter(isPersonMessage);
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
