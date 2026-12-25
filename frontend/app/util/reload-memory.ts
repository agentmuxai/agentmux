// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the window showed a moment before it reloaded, for the first frame after it: figures and widths that
 * otherwise arrive a second or more later and move what is already drawn. Written once, as the page goes away,
 * and only used while it is seconds old. It is a stand-in for a first frame, never an answer to a question the
 * app still has to ask.
 */

const PREFIX = "reload-memory:";

/** Longer than a window takes to reload, short enough that what it showed is still about true. */
export const RELOAD_MEMORY_MS = 15_000;

const readers = new Map<string, () => unknown>();
let listening = false;

/** Keep `read`'s value over a reload under `key`; `undefined` or `null` keeps nothing. Returns the undo. */
export function rememberOverReload(key: string, read: () => unknown): () => void {
    readers.set(key, read);
    if (!listening && typeof window !== "undefined") {
        listening = true;
        window.addEventListener("pagehide", saveReloadMemory);
    }
    return () => {
        if (readers.get(key) === read) readers.delete(key);
    };
}

export function saveReloadMemory(): void {
    for (const [key, read] of readers) {
        const value = read();
        try {
            if (value === undefined || value === null) sessionStorage.removeItem(PREFIX + key);
            else sessionStorage.setItem(PREFIX + key, JSON.stringify({ at: Date.now(), value }));
        } catch {
            // No storage, or it is full: the next first frame goes without.
        }
    }
}

export function recallFromReload<T>(key: string): T | undefined {
    try {
        const raw = sessionStorage.getItem(PREFIX + key);
        if (!raw) return undefined;
        const { at, value } = JSON.parse(raw) as { at: number; value: T };
        return Date.now() - at <= RELOAD_MEMORY_MS ? value : undefined;
    } catch {
        return undefined;
    }
}
