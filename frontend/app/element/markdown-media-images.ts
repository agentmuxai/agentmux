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
 *    do not download the bytes again. srv sends an ETag and `Cache-Control: private, no-cache` (`stream-local-file`),
 *    so a cached entry is confirmed with one conditional request and answered `304` when the file has not changed —
 *    a file rewritten at the same path (a regenerated screenshot) is noticed instead of showing the old bytes.
 *
 * Callers own their object URL and must revoke it; this module never holds one. A caller's abort signal stops that
 * caller waiting for the bytes; it never cancels a fetch another figure shares (the bytes still land in the cache).
 */

import { fetchMediaBlobResult, MediaTooLargeError, type MediaOwner } from "./local-media";

/** At most this many image reads are in flight (the app's own HTTP pool is 6 per host). */
export const IMAGE_FETCH_MAX_IN_FLIGHT = 6;
/** How many blobs are kept for a later mount or a re-opened document. */
export const IMAGE_BLOB_CACHE_MAX_ENTRIES = 128;
/** And the most bytes they may hold, so a document of large screenshots cannot pin the heap. */
export const IMAGE_BLOB_CACHE_MAX_BYTES = 16 * 1024 * 1024;

interface Entry {
    blob: Blob;
    bytes: number;
    /** srv's validator for `blob`; null when it sent none, so the entry is only ever trusted as it is. */
    etag: string | null;
}

const cache = new Map<string, Entry>();
const inFlight = new Map<string, Promise<Blob>>();
let cacheBytes = 0;
let active = 0;
const waiters: (() => void)[] = [];

function keyOf(path: string, owner: MediaOwner | undefined, type: string | undefined): string {
    return `${owner?.blockId ?? ""}\u0000${type ?? ""}\u0000${path}`;
}

function remember(key: string, blob: Blob, etag: string | null): void {
    if (blob.size > IMAGE_BLOB_CACHE_MAX_BYTES) return;
    // Replacing an entry (a revalidation that brought new bytes) must give its old bytes back to the budget first,
    // or the counter only grows and eventually evicts the whole cache on every insert.
    const previous = cache.get(key);
    if (previous) cacheBytes -= previous.bytes;
    cache.delete(key);
    cache.set(key, { blob, bytes: blob.size, etag });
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

/** Rejects with this when the caller that asked is gone; the shared read is left alone. */
function abortError(): Error {
    return typeof DOMException === "function" ? new DOMException("The caller stopped waiting", "AbortError") : new Error("aborted");
}

/**
 * Gives this caller its own view of a shared read: it rejects as soon as the caller aborts, while the read itself
 * keeps going for the other figures waiting on it (and fills the cache for a later mount).
 */
function callerScoped(shared: Promise<Blob>, signal?: AbortSignal): Promise<Blob> {
    if (!signal) return shared;
    if (signal.aborted) return Promise.reject(abortError());
    return new Promise<Blob>((resolve, reject) => {
        const onAbort = () => {
            signal.removeEventListener("abort", onAbort);
            reject(abortError());
        };
        signal.addEventListener("abort", onAbort, { once: true });
        shared.then(
            (blob) => {
                signal.removeEventListener("abort", onAbort);
                resolve(blob);
            },
            (e) => {
                signal.removeEventListener("abort", onAbort);
                reject(e);
            }
        );
    });
}

/** Clears the shared entry, unless another read has already taken its place. */
function drop(key: string, promise: Promise<Blob>): void {
    if (inFlight.get(key) === promise) inFlight.delete(key);
}

/** Stores the read in `inFlight` so figures that ask meanwhile share it, and settles it exactly once. */
function track(key: string, start: () => Promise<Blob>): Promise<Blob> {
    const promise: Promise<Blob> = limited(start).then(
        (blob) => {
            drop(key, promise);
            return blob;
        },
        (e: unknown) => {
            drop(key, promise);
            throw e;
        }
    );
    inFlight.set(key, promise);
    // A caller may be the only one waiting and may abort: the read's own failure must not surface as an unhandled
    // rejection (a still-waiting figure still gets it through `promise` above).
    void promise.catch(() => {});
    return promise;
}

/** Downloads a file that has no cached bytes. No caller's signal: the read is shared, not that caller's own. */
function fetchNew(key: string, path: string, opts: ImageBytesOpts): Promise<Blob> {
    return track(key, async () => {
        const result = await fetchMediaBlobResult(path, {
            maxBytes: opts.maxBytes,
            type: opts.type,
            blockId: opts.blockId,
        });
        // It had no validator to present, so srv cannot have answered 304; fail closed rather than cache nothing.
        if (!result.blob) throw new Error("media read answered 304 without a validator");
        remember(key, result.blob, result.etag);
        return result.blob;
    });
}

/** Asks srv whether a cached blob is still the file on disk; shares that one conditional read with other figures. */
function revalidate(key: string, path: string, opts: ImageBytesOpts, hit: Entry): Promise<Blob> {
    const shared = inFlight.get(key);
    if (shared) return shared;
    return track(key, async () => {
        const result = await fetchMediaBlobResult(path, {
            maxBytes: opts.maxBytes,
            type: opts.type,
            blockId: opts.blockId,
            ifNoneMatch: hit.etag ?? undefined,
        });
        if (result.notModified) return hit.blob;
        if (!result.blob) throw new Error("media revalidation answered neither 304 nor bytes");
        remember(key, result.blob, result.etag);
        return result.blob;
    });
}

export interface ImageBytesOpts {
    maxBytes?: number;
    /** Force the blob's MIME type (an SVG must be `image/svg+xml` to render). */
    type?: string;
    blockId?: string;
    /** Stops this caller waiting; a read another figure shares is left alone. */
    signal?: AbortSignal;
}

/**
 * The bytes of a local image, from the cache (after confirming it is still current), an in-flight read, or a new
 * rate-limited one.
 * Throws `MediaTooLargeError` over the cap and the srv refusal otherwise, as `fetchMediaBlob` does.
 */
export function fetchImageBlob(path: string, opts: ImageBytesOpts = {}): Promise<Blob> {
    const key = keyOf(path, { blockId: opts.blockId }, opts.type);
    const hit = cache.get(key);
    if (hit) {
        // Refresh the LRU position.
        cache.delete(key);
        cache.set(key, hit);
        // With a validator, confirm the bytes before showing them: a re-opened document must not show an image that
        // was regenerated since it was cached. Without one (an older srv), the cached bytes are all there is to trust.
        const read = hit.etag ? revalidate(key, path, opts, hit) : Promise.resolve(hit.blob);
        return callerScoped(read, opts.signal);
    }
    const shared = inFlight.get(key);
    if (shared) return callerScoped(shared, opts.signal);
    return callerScoped(fetchNew(key, path, opts), opts.signal);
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
