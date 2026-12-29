// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * srv keeps a scope's recent events and, to a window that reconnects and subscribes again, sends them all again,
 * oldest first. A subscriber that adds each event to what it shows would add them twice. They are told from new ones
 * by their place in the order they came, not by their words alone: a command may well print the same line twice.
 */

// What is held to compare with: never less than srv keeps for one scope (`MAX_PERSIST`, `MAX_KEPT_BYTES_PER_SCOPE`).
const KEPT = 4096;
const KEPT_CHARS = 2 * 1024 * 1024;

const reconnects = new Set<() => void>();

/** For mps.ts: the window's subscriptions are about to be sent again. */
export function announceMpsReconnect(): void {
    for (const listener of reconnects) listener();
}

function chars(data: object): number {
    const content = (data as { content?: unknown }).content;
    return typeof content === "string" ? content.length : 0;
}

function same(a: object, b: object): boolean {
    const keys = Object.keys(a);
    return keys.length === Object.keys(b).length && keys.every((k) => (a as any)[k] === (b as any)[k]);
}

/**
 * `handler` for one subscription to one scope, which after a reconnect is not given the events it has had already.
 * Call `dispose` when the subscription ends.
 */
export function withoutResent<T extends object>(handler: (data: T) => void): { handle(data: T): void; dispose(): void } {
    const had: T[] = [];
    let held = 0;
    /** Where the events sent again have got to among those had; null when none are expected. */
    let at: number | null = null;
    const reconnected = () => {
        at = 0;
    };
    reconnects.add(reconnected);
    return {
        handle(data) {
            if (at !== null) {
                let found = at;
                while (found < had.length && !same(had[found], data)) found++;
                if (found < had.length) {
                    at = found + 1;
                    return;
                }
                // The first one not had is new, and so is everything after it.
                at = null;
            }
            had.push(data);
            held += chars(data);
            while (had.length > KEPT || (had.length > 1 && held - chars(had[0]) >= KEPT_CHARS)) held -= chars(had.shift()!);
            handler(data);
        },
        dispose() {
            reconnects.delete(reconnected);
        },
    };
}
