// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A one-shot "the person already asked to sign in" for a pane. A pane never starts a sign-in on its own
 * (launch-flow.ts); first start's button is that ask, made before the agent's pane exists.
 */

/** An ask no launch took up in this time is forgotten: a later open must not start a sign-in. */
const REQUEST_TTL_MS = 120_000;

const asked = new Map<string, number>();

export function requestSignIn(blockId: string): void {
    asked.set(blockId, Date.now());
}

export function cancelSignInRequest(blockId: string): void {
    asked.delete(blockId);
}

export function takeSignInRequest(blockId: string): boolean {
    const at = asked.get(blockId);
    asked.delete(blockId);
    return at !== undefined && Date.now() - at <= REQUEST_TTL_MS;
}
