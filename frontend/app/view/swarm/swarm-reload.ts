// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The reloads Fleet's and Atlas's models ask for after an event. Each pane has a model of its own (its selection and
 * open rows are its own), so the same events ask twice. Asks are gathered for `RELOAD_WINDOW_MS`, longer while the
 * person types (agent/typing-pace.ts), then run together, and models that ask srv for the same list then share the
 * request.
 */

import { pacedByTyping } from "../agent/typing-pace";

/** How long asks are gathered before they run. The window opens at the first one and later ones don't push it back. */
export const RELOAD_WINDOW_MS = 500;

const due = new Set<() => void>();
let cancelWait: (() => void) | undefined;

/** Run `reload` with the others that are due. A reload already asked for is not run twice. */
export function reloadSoon(reload: () => void): void {
    due.add(reload);
    if (cancelWait) return;
    const pace = pacedByTyping(RELOAD_WINDOW_MS);
    const handle = pace.request(() => {
        cancelWait = undefined;
        const now = [...due];
        due.clear();
        for (const run of now) run();
    });
    cancelWait = () => pace.cancel(handle);
}

/** Take back what a disposed model asked for. */
export function dropReloads(reloads: readonly (() => void)[]): void {
    for (const reload of reloads) due.delete(reload);
    if (due.size > 0) return;
    cancelWait?.();
    cancelWait = undefined;
}

const asking = new Map<string, Promise<unknown>>();

/**
 * One request for everyone who asks for `list` in the same turn. Never for a later asker: an event may have changed
 * the list since the request was sent.
 */
export function askOnce<T>(list: string, ask: () => Promise<T>): Promise<T> {
    let answer = asking.get(list) as Promise<T> | undefined;
    if (!answer) {
        answer = ask();
        asking.set(list, answer);
        queueMicrotask(() => asking.delete(list));
    }
    return answer;
}
