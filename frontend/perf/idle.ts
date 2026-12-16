// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Idle-time work that is not needed for the frame that answers a gesture (e.g. rebuilding a canvas after a theme
// settle). `requestIdleCallback` with a timeout so it still runs when the page never goes idle; a task where the
// browser has no requestIdleCallback (tests, workers).

/** How long work moved to idle may wait before it must run (ms). */
export const IDLE_TIMEOUT_MS = 200;

/** Runs `cb` when the browser is idle (at most `timeoutMs` later). Returns what cancels it. */
export function afterIdle(cb: () => void, timeoutMs: number = IDLE_TIMEOUT_MS): () => void {
    if (typeof requestIdleCallback === "function") {
        const id = requestIdleCallback(() => cb(), { timeout: timeoutMs });
        return () => cancelIdleCallback(id);
    }
    const id = setTimeout(cb, 0);
    return () => clearTimeout(id);
}
