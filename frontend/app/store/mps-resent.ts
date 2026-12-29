// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * srv keeps a scope's recent events and, to a window that reconnects and subscribes again, sends them all again. A
 * subscriber that adds each event to what it shows would add them twice. So at a reconnect what it has had is counted,
 * event by whole event, and that many of each are passed over: a command may well print the same line twice, and a
 * second copy of it is still new. Matching by count, not by place, because what is sent again need not start where the
 * subscriber's own history does (srv sends a scope's kept events once a connection, so a pane mounted again on it has
 * only the newest).
 */

// What is held to compare with: never less than srv keeps for one scope (`MAX_PERSIST`, `MAX_KEPT_BYTES_PER_SCOPE`).
const KEPT = 4096;
const KEPT_CHARS = 2 * 1024 * 1024;
// The resent events follow the new subscription at once: after this long they are not looked for.
const RESENT_WITHIN_MS = 30_000;

const reconnects = new Set<() => void>();

/** For mps.ts: the window's subscriptions are about to be sent again. */
export function announceMpsReconnect(): void {
    for (const listener of reconnects) listener();
}

function chars(data: object): number {
    const content = (data as { content?: unknown }).content;
    return typeof content === "string" ? content.length : 0;
}

/**
 * `handler` for one subscription to one scope, which after a reconnect is not given the events it has had already.
 * Call `dispose` when the subscription ends.
 */
export function withoutResent<T extends object>(handler: (data: T) => void): { handle(data: T): void; dispose(): void } {
    const had: T[] = [];
    let held = 0;
    /** After a reconnect, how many of each event had may still come again. */
    let again: Map<string, number> | null = null;
    let forget: ReturnType<typeof setTimeout> | undefined;
    const done = () => {
        clearTimeout(forget);
        again = null;
    };
    const reconnected = () => {
        done();
        if (had.length === 0) return;
        again = new Map();
        for (const data of had) {
            const event = JSON.stringify(data);
            again.set(event, (again.get(event) ?? 0) + 1);
        }
        forget = setTimeout(done, RESENT_WITHIN_MS);
    };
    /** Whether `data` is one of those had, sent again; it is then counted off. */
    const sentAgain = (data: T): boolean => {
        if (!again) return false;
        const event = JSON.stringify(data);
        const left = again.get(event);
        if (!left) return false;
        if (left > 1) again.set(event, left - 1);
        else again.delete(event);
        if (again.size === 0) done();
        return true;
    };
    reconnects.add(reconnected);
    return {
        handle(data) {
            if (sentAgain(data)) return;
            had.push(data);
            held += chars(data);
            while (had.length > KEPT || (had.length > 1 && held - chars(had[0]) >= KEPT_CHARS)) held -= chars(had.shift()!);
            handler(data);
        },
        dispose() {
            done();
            reconnects.delete(reconnected);
        },
    };
}
