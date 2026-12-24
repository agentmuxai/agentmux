// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which incoming jekts wait on the person: a `TIER=sensitive` jekt with `ESCALATE=required`, which the agent must not
 * act on until it is released, **that srv says it passed to the person** (its leader's Raise, the timer's, or at once
 * when the agent has no leader to ask; docs/specs/SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md section 3). The
 * window never decides that by itself: a message srv has not named draws no card, and the pane asks srv how it stands.
 * It waits until the person next sends in the pane, or dismisses it.
 */

import type { DocumentNode, JektMessageNode } from "@/app/agent-model/node-types";

/** When the jekt reached the pane: a held one waited `heldForSecs` after its send time. */
export function deliveredAt(node: JektMessageNode): number {
    return node.timestamp + (node.heldForSecs ?? 0) * 1000;
}

/** An incoming jekt whose marker says it needs a confirmation. An agent's own send is never one. */
export function needsConfirmation(node: DocumentNode): node is JektMessageNode {
    return node.type === "jekt_message" && node.direction === "incoming" && node.tier === "sensitive" && node.escalate === "required";
}

const NO_MESSAGES: ReadonlySet<string> = new Set<string>();

/** The key a dismissal is remembered by: the message id the sender's marker carries, else the node's. */
export const dismissalKey = (node: JektMessageNode): string => node.msgId || node.id;

/**
 * A turn the person sent. The pane also writes `user_message` nodes the person did not: the start-up document and
 * a Swarm Supervisor continuation. They confirm nothing. A Swarm broadcast copy is the person's words, so it counts.
 */
const isFromPerson = (node: DocumentNode): boolean =>
    node.type === "user_message" && !node.supervisor && !node.system && !node.isStartup;

/** The jekts that need a confirmation and came after the person's last message, newest first. Reads from the end and stops at
 *  that message, so a long transcript costs the length of its tail. */
function* sinceThePerson(nodes: readonly DocumentNode[]): Generator<JektMessageNode> {
    for (let i = nodes.length - 1; i >= 0; i--) {
        const node = nodes[i];
        if (isFromPerson(node)) return;
        if (needsConfirmation(node)) yield node;
    }
}

/**
 * The jekts waiting on the person, oldest first: those after the person's last message in `nodes` that srv passed to
 * them (`raised`) and they have not dismissed. A message in `held` is in its agent's lead's hands.
 */
export function jektsAwaitingYou(
    nodes: readonly DocumentNode[],
    dismissed: ReadonlySet<string>,
    raised: ReadonlySet<string> = NO_MESSAGES,
    held: ReadonlySet<string> = NO_MESSAGES
): JektMessageNode[] {
    const out: JektMessageNode[] = [];
    for (const node of sinceThePerson(nodes)) {
        const key = dismissalKey(node);
        if (raised.has(key) && !dismissed.has(key) && !held.has(key)) out.push(node);
    }
    return out.reverse();
}

/** The ids of the live jekts that need a confirmation and that srv names neither as the lead's nor as the person's: what the pane
 *  asks srv about. */
export function unnamedBySrv(nodes: readonly DocumentNode[], raised: ReadonlySet<string>, held: ReadonlySet<string>): string[] {
    const out: string[] = [];
    for (const node of sinceThePerson(nodes)) {
        const key = dismissalKey(node);
        if (!node.replayed && !raised.has(key) && !held.has(key)) out.push(key);
    }
    return out;
}
