// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which held message each send on its way is. When the agent leaves the pane (Move here), srv takes the held messages along,
 * and this pane may be sending one of them just then, or before it knows: the send names the held message, so srv knows that
 * the two are one.
 */
const heldOf = new Map<string, string>();

/** The message `messageId` that goes out now is the held one `heldId`. */
export function sendsHeld(messageId: string, heldId: string): void {
    heldOf.set(messageId, heldId);
}

/** What the send of `messageId` says about it. Asked once, as it goes. */
export function heldSend(messageId: string): { held_id?: string } {
    const held_id = heldOf.get(messageId);
    heldOf.delete(messageId);
    return held_id ? { held_id } : {};
}
