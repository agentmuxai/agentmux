// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane moved to another tab of its window mounts there before the old one is disposed, both under one block id. What
 * is kept by block id is then the newer pane's, and the old one's cleanup must leave it.
 */
const latest = new Map<string, object>();

/**
 * Call as a pane mounts what it keeps under `blockId`; `what` names which of the things it keeps. The answer, asked at
 * cleanup, says whether that is still this caller's to remove: false once a newer pane has claimed it.
 */
export function claimForBlock(what: string, blockId: string): () => boolean {
    const key = `${what}:${blockId}`;
    const mine = {};
    latest.set(key, mine);
    return () => latest.get(key) === mine && latest.delete(key);
}
