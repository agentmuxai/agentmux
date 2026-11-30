// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The blob URLs of a local media file that one surface has already read and another can show: the inline video player
 * has the whole file (or its first 2 MB, for the poster) as a blob URL, and the enlarged player over the tab would
 * otherwise read the same bytes from srv a second time before it could draw a frame.
 *
 * The surface that made a URL owns it. A borrower holds it open: when the owner is done (the row went away, the
 * player failed) while a borrower still holds it, the URL is revoked when the last borrower lets go, so an enlarged
 * video is never cut off by the message row under it unmounting.
 */

interface Shared {
    url: string;
    bytes: number;
    holders: number;
    retired: boolean;
}

const shared = new Map<string, Shared>();

/** What a file is shared under: the pane asking (a container agent's paths are its own) and the path. */
export function mediaShareKey(path: string, blockId: string | undefined, part: "file" | "poster"): string {
    return `${part}|${blockId ?? ""}|${path}`;
}

/** The owner offers a blob URL it made. Returns what the owner calls instead of revoking the URL. */
export function shareMediaBlob(key: string, url: string, bytes: number): () => void {
    const entry: Shared = { url, bytes, holders: 0, retired: false };
    // A newer share of the same file (the same video in a second message) only takes the name: the older URL is still
    // what its own player shows, and goes when that player is done with it.
    shared.set(key, entry);
    return () => retire(key, entry);
}

function retire(key: string, entry: Shared): void {
    entry.retired = true;
    if (shared.get(key) === entry) shared.delete(key);
    if (entry.holders === 0) URL.revokeObjectURL(entry.url);
}

/** A borrower takes the URL, if some surface has it. `release` is called once, when the borrower is done. */
export function borrowMediaBlob(key: string): { url: string; bytes: number; release: () => void } | undefined {
    const entry = shared.get(key);
    if (!entry) return undefined;
    entry.holders++;
    let released = false;
    return {
        url: entry.url,
        bytes: entry.bytes,
        release: () => {
            if (released) return;
            released = true;
            entry.holders--;
            if (entry.retired && entry.holders === 0) URL.revokeObjectURL(entry.url);
        },
    };
}
