// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The bytes of the local images a Markdown document shows, shared by all of its figures.
 *
 * A document may reference hundreds of small files (an icon catalogue is ~1,300 references to ~1,000 files),
 * and each was one authed GET through srv. This module:
 *
 *  - shares one fetch per (path, pane, MIME type): a file referenced twice is downloaded once, and both figures
 *    get the same `Blob` (each still makes its own object URL, which it revokes on unmount);
 *  - caps how many image fetches are in flight at once, so a document cannot put 1,000 continuations on the main
 *    thread or swamp the app's HTTP connections;
 *  - keeps the most recent blobs in a small LRU, so re-mounting a figure (a virtual list) and re-opening a document
 *    do not fetch again. srv also sends an ETag and `Cache-Control: private, no-cache` (`stream-local-file`), so a
 *    request that does go out is answered `304` when the file has not changed.
 *
 * Callers own their object URL and must revoke it; this module never holds one. A caller's abort signal cancels the
 * fetch it started, but not one another figure already shares.
 */

import { fetchMediaBlob, MediaTooLargeError, type MediaOwner } from "./local-media";

/** At most this many image reads are in flight (the app's own HTTP pool is 6 per host). */
export const IMAGE_FETCH_MAX_IN_FLIGHT = 6;
/** How many blobs are kept for a later mount or a re-opened document. */
export const IMAGE_BLOB_CACHE_MAX_ENTRIES = 128;
/** And the most bytes they may hold, so a document of large screenshots cannot pin the heap. */
export const IMAGE_BLOB_CACHE_MAX_BYTES = 16 * 1024 * 1024;

interface Entry {
    blob: Blob;
    bytes: number;
}

const cache = new Map<string, Entry>();
const inFlight = new Map<string, Promise<Blob>>();
let cacheBytes = 0;
let active = 0;
const waiters: (() => void)[] = [];

function keyOf(path: string, owner: MediaOwner | undefined, type: string | undefined): string {
    return `${owner?.blockId ?? ""}\u0000${type ?? ""}\u0000${path}`;
}

function remember(key: string, blob: Blob): void {
    if (blob.size > IMAGE_BLOB_CACHE_MAX_BYTES) return;
    cache.delete(key);
    cache.set(key, { blob, bytes: blob.size });
    cacheBytes += blob.size;
    // A Map keeps insertion order: the oldest entry is the first key.
    while (cache.size > IMAGE_BLOB_CACHE_MAX_ENTRIES || cacheBytes > IMAGE_BLOB_CACHE_MAX_BYTES) {
        const oldest = cache.keys().next().value;
        if (oldest == null) break;
        const e = cache.get(oldest);
        cache.delete(oldest);
        cacheBytes -= e?.bytes ?? 0;
    }
}

/** Runs `task` with at most `IMAGE_FETCH_MAX_IN_FLIGHT` at once. */
function limited<T>(task: () => Promise<T>): Promise<T> {
    return new Promise<T>((resolve, reject) => {
        const run = () => {
            active++;
            task()
                .then(resolve, reject)
                .finally(() => {
                    active--;
                    waiters.shift()?.();
                });
        };
        if (active < IMAGE_FETCH_MAX_IN_FLIGHT) run();
        else waiters.push(run);
    });
}

export interface ImageBytesOpts {
    maxBytes?: number;
    /** Force the blob's MIME type (an SVG must be `image/svg+xml` to render). */
    type?: string;
    blockId?: string;
    /** Cancels the fetch this call starts; a fetch another figure already shares is left alone. */
    signal?: AbortSignal;
}

/**
 * The bytes of a local image, from the cache, an in-flight fetch, or a new (rate-limited) one.
 * Throws `MediaTooLargeError` over the cap and the srv refusal otherwise, as `fetchMediaBlob` does.
 */
export function fetchImageBlob(path: string, opts: ImageBytesOpts = {}): Promise<Blob> {
    const key = keyOf(path, { blockId: opts.blockId }, opts.type);
    const hit = cache.get(key);
    if (hit) {
        // Refresh the LRU position.
        cache.delete(key);
        cache.set(key, hit);
        return Promise.resolve(hit.blob);
    }
    const shared = inFlight.get(key);
    if (shared) return shared;
    const owner: MediaOwner = { blockId: opts.blockId };
    const promise = limited(() =>
        fetchMediaBlob(path, {
            maxBytes: opts.maxBytes,
            type: opts.type,
            signal: opts.signal,
            blockId: owner.blockId,
        })
    ).then(
        (blob) => {
            inFlight.delete(key);
            remember(key, blob);
            return blob;
        },
        (e: unknown) => {
            inFlight.delete(key);
            throw e;
        }
    );
    inFlight.set(key, promise);
    return promise;
}

/** Forget every cached blob and the queue (tests; a sign-out that must not keep another account's files). */
export function __resetImageBlobCache(): void {
    cache.clear();
    inFlight.clear();
    cacheBytes = 0;
    waiters.length = 0;
    // Test-only: no real fetch may be left counted from the test that made it.
    active = 0;
}

export { MediaTooLargeError };
