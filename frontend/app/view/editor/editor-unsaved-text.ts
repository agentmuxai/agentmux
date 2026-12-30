// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Unsaved Editor text, kept across a reload of the page the way a composer draft is (agent/reload-persistence.ts): in
 * sessionStorage, which only a reload of the same window reads back. That is not only memory: Chromium writes it into the
 * browser profile's folder and may leave it there after the window is closed. The text may hold a secret, so it is dropped
 * as soon as its tab is saved, discarded or closed. It is stored on a pause in the typing and, whatever is pending, on
 * `pagehide`, which a reload fires.
 *
 * A pane that only moves within its window (a minimize beside another pane, a drag of its tab) is torn down and built
 * again: the stored text is how the new Editor gets it, so it goes only once the pane proves to be gone.
 */

import { isHostApp } from "@/app/init/host-detect";
import { PANE_GONE_AFTER_MS, whenPaneGone } from "@/app/util/pane-gone-delay";
import type { TabEncoding } from "./editor-encoding";

const PREFIX = "agentmux:editor-unsaved:";
const WRITE_DELAY_MS = 500;
/** The storage is small and shared with the composer drafts: a longer text is not kept, and the page asks before it goes. */
const MAX_CHARS = 2_000_000;

/** One tab's unsaved text and what a later save of it needs. */
export interface UnsavedText {
    path: string;
    text: string;
    /** The hash of the file's content the text was started from ("" for a new one): how a change on disk is told. */
    hash: string;
    encoding?: TabEncoding;
}

function storage(): Storage | null {
    try {
        return sessionStorage;
    } catch {
        return null;
    }
}

const keyOf = (blockId: string, path: string): string => `${PREFIX}${blockId}:${path}`;

const keysUnder = (prefix: string): string[] => Object.keys(storage() ?? {}).filter((key) => key.startsWith(prefix));

function write(blockId: string, kept: UnsavedText): boolean {
    if (kept.text.length > MAX_CHARS) return false;
    try {
        storage()?.setItem(keyOf(blockId, kept.path), JSON.stringify(kept));
        return storage() !== null;
    } catch {
        return false; // full
    }
}

/** What is kept for a pane. */
export function unsavedTextOf(blockId: string): UnsavedText[] {
    return keysUnder(keyOf(blockId, "")).flatMap((key) => {
        try {
            const kept = JSON.parse(storage()?.getItem(key) ?? "null") as UnsavedText | null;
            return typeof kept?.path === "string" && typeof kept.text === "string" ? [kept] : [];
        } catch {
            return [];
        }
    });
}

const paneOf = (key: string): string => key.slice(PREFIX.length).split(":", 1)[0];

/** The panes with kept text, also those not shown since the reload. */
export function blocksWithUnsavedText(): string[] {
    return [...new Set(keysUnder(PREFIX).map(paneOf))];
}

/** How many texts are kept for panes with no Editor yet (`hasEditor`): nothing else in the page holds those. */
export function keptWithoutEditor(hasEditor: (blockId: string) => boolean): number {
    return keysUnder(PREFIX).filter((key) => !hasEditor(paneOf(key))).length;
}

/** Forget what is kept for one pane, or for all of them (a page about to be another window). */
export function dropUnsavedText(blockId?: string): void {
    for (const key of keysUnder(blockId === undefined ? PREFIX : keyOf(blockId, ""))) storage()?.removeItem(key);
}

/** Each pane's keeper: one built later for the same pane takes over from the one before it. */
const keepers = new Map<string, UnsavedTextKeeper>();
/** Set once the window is on its way out, so that what was discarded is not stored again as the page goes. */
let closing = false;

/** Keeps one pane's unsaved text stored as `unsaved` says it is. */
export class UnsavedTextKeeper {
    private readonly stored: Map<string, UnsavedText>;
    private timer: ReturnType<typeof setTimeout> | undefined;
    private lastChange = 0;
    /** When a close was last answered with discard, until something changes again. */
    private discardedAt: number | undefined;

    constructor(
        private readonly blockId: string,
        private readonly unsaved: () => UnsavedText[]
    ) {
        // The Editor before this one may not be gone yet (a maximized pane): its last typing is stored first.
        keepers.get(blockId)?.flush();
        this.stored = new Map(unsavedTextOf(blockId).map((kept) => [kept.path, kept]));
        keepers.set(blockId, this);
    }

    /** What a reload left here. */
    left(): UnsavedText[] {
        return [...this.stored.values()];
    }

    /** The text or the tabs changed: stored once the typing pauses. A key costs a clock read, not a timer. */
    changed(): void {
        this.discardedAt = undefined;
        this.lastChange = performance.now();
        this.timer ??= setTimeout(this.onPause, WRITE_DELAY_MS);
    }

    private readonly onPause = (): void => {
        this.timer = undefined;
        const wait = this.lastChange + WRITE_DELAY_MS - performance.now();
        if (wait > 0) this.timer = setTimeout(this.onPause, wait);
        else this.flush();
    };

    /** Store what is unsaved now and drop the rest. False when a text could not be stored. */
    flush(): boolean {
        clearTimeout(this.timer);
        this.timer = undefined;
        if (closing || keepers.get(this.blockId) !== this) return true;
        const now = this.unsaved();
        for (const path of [...this.stored.keys()].filter((p) => !now.some((kept) => kept.path === p))) {
            storage()?.removeItem(keyOf(this.blockId, path));
            this.stored.delete(path);
        }
        let all = true;
        for (const kept of now) {
            const had = this.stored.get(kept.path);
            if (had?.text === kept.text && had.hash === kept.hash && had.encoding === kept.encoding) continue;
            if (write(this.blockId, kept)) this.stored.set(kept.path, kept);
            else all = false;
        }
        return all;
    }

    /** A close was answered with discard: the text stays stored only if the close then does not happen. */
    discarded(): void {
        this.discardedAt = performance.now();
    }

    /** Nothing of this pane counts as stored any more. */
    forget(): void {
        clearTimeout(this.timer);
        this.timer = undefined;
        this.stored.clear();
    }

    /**
     * The Editor is going. What it holds unsaved is stored for the one its pane may be built with next; once no pane of
     * the window has this block, it was closed or went to another window, and the text goes with it. An Editor that goes
     * because its close was answered with discard takes the text at once.
     */
    dispose(stillInWindow: () => boolean | undefined): void {
        const discarded = this.discardedAt !== undefined && performance.now() - this.discardedAt < PANE_GONE_AFTER_MS;
        if (!discarded) this.flush();
        if (keepers.get(this.blockId) !== this) return;
        keepers.delete(this.blockId);
        if (discarded) return dropUnsavedText(this.blockId);
        whenPaneGone(
            () => keepers.has(this.blockId) || stillInWindow(),
            () => dropUnsavedText(this.blockId)
        );
    }
}

/** The close of the pane `blockId` was answered with discard. */
export function markDiscarded(blockId: string): void {
    keepers.get(blockId)?.discarded();
}

/** Store everything now. False when a text could not be stored. */
function flushAll(): boolean {
    return [...keepers.values()].map((keeper) => keeper.flush()).every(Boolean);
}

/**
 * The window is about to close, every question answered: forget what is kept and store no more. Call what this returns if
 * the window stays after all.
 */
export function forgetUnsavedTextForClose(): () => void {
    closing = true;
    for (const keeper of keepers.values()) keeper.forget();
    dropUnsavedText();
    return () => {
        closing = false;
        flushAll();
    };
}

if (typeof window !== "undefined") {
    window.addEventListener("pagehide", () => void flushAll());
    // Text that can't be kept: the browser asks before the page goes. The desktop app does not ask before it reloads its
    // window, so that text is lost there.
    window.addEventListener("beforeunload", (e) => {
        if (!flushAll() && !isHostApp()) e.preventDefault();
    });
}

/** Test hook: forget the page's own copies, as a reload does. */
export function resetUnsavedTextForTests(): void {
    keepers.clear();
    closing = false;
}
