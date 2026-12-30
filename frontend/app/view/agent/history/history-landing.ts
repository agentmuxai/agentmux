// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * When a History reader that Up asked for a message stands on it, for who waits to show it (open-history-tab.ts). By the
 * request's own number (`HistoryAt.n`), so the wait can start before there is a tab.
 */

const waiting = new Map<number, () => void>();

/** The reader is where request `n` asked it to be, or could not get there. */
export function noteHistoryLanded(n: number | undefined): void {
    if (n !== undefined) waiting.get(n)?.();
}

/** Resolves when it is, and after `atMostMs` in any case. */
export function historyLanded(n: number, atMostMs: number): Promise<void> {
    return new Promise((resolve) => {
        const done = (): void => {
            clearTimeout(timer);
            waiting.delete(n);
            resolve();
        };
        const timer = setTimeout(done, atMostMs);
        waiting.set(n, done);
    });
}
