// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The shared image-bytes cache: one read per file, at most IMAGE_FETCH_MAX_IN_FLIGHT at once, a later mount or a
 * re-opened document served from the cache after srv confirms it with its ETag, and one caller's abort left to that
 * caller alone. The per-image layout cost is the other half (markdown-media.tsx); this file pins the fetch side.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

interface Call {
    path: string;
    opts: { ifNoneMatch?: string; signal?: AbortSignal; [k: string]: unknown };
    resolve: (r: { blob: Blob | null; etag: string | null; notModified: boolean }) => void;
    reject: (e: unknown) => void;
}

const h = vi.hoisted(() => ({ calls: [] as Call[] }));

vi.mock("./local-media", () => ({
    fetchMediaBlobResult: (path: string, opts: Call["opts"]) =>
        new Promise<{ blob: Blob | null; etag: string | null; notModified: boolean }>((resolve, reject) => {
            h.calls.push({ path, opts, resolve, reject });
        }),
    MediaTooLargeError: class MediaTooLargeError extends Error {
        size = 0;
    },
}));

import { __resetImageBlobCache, IMAGE_FETCH_MAX_IN_FLIGHT, fetchImageBlob } from "./markdown-media-images";

const blob = (n = 1) => new Blob([new Uint8Array(n)]);
const ok = (b: Blob, etag: string | null = null) => ({ blob: b, etag, notModified: false });
const notModified = (etag: string | null = null) => ({ blob: null, etag, notModified: true });

beforeEach(() => {
    __resetImageBlobCache();
    h.calls.length = 0;
});

describe("fetchImageBlob", () => {
    it("reads a path once while it is in flight, and serves it from the cache after when srv sent no ETag", async () => {
        const a = fetchImageBlob("a.png");
        const b = fetchImageBlob("a.png");
        expect(h.calls).toHaveLength(1);
        const bytes = blob();
        h.calls[0].resolve(ok(bytes));
        await expect(a).resolves.toBe(await b);
        await fetchImageBlob("a.png");
        expect(h.calls).toHaveLength(1);
    });

    it("confirms a cached blob with its ETag, and keeps it on 304", async () => {
        const first = fetchImageBlob("a.png");
        const bytes = blob();
        h.calls[0].resolve(ok(bytes, '"v1"'));
        await expect(first).resolves.toBe(bytes);

        const again = fetchImageBlob("a.png");
        expect(h.calls).toHaveLength(2);
        expect(h.calls[1].opts.ifNoneMatch).toBe('"v1"');
        h.calls[1].resolve(notModified('"v1"'));
        await expect(again).resolves.toBe(bytes);
    });

    it("shows the new bytes when the file changed since it was cached", async () => {
        const first = fetchImageBlob("a.png");
        h.calls[0].resolve(ok(blob(1), '"v1"'));
        await first;

        const changed = fetchImageBlob("a.png");
        const newer = blob(2);
        h.calls[1].resolve(ok(newer, '"v2"'));
        await expect(changed).resolves.toBe(newer);

        // The next read presents the newer validator.
        fetchImageBlob("a.png");
        expect(h.calls[2].opts.ifNoneMatch).toBe('"v2"');
        h.calls[2].resolve(notModified('"v2"'));
    });

    it("keeps at most IMAGE_FETCH_MAX_IN_FLIGHT reads going, and starts the queued one when one ends", async () => {
        for (let i = 0; i < IMAGE_FETCH_MAX_IN_FLIGHT; i++) fetchImageBlob(`p${i}.png`);
        expect(h.calls).toHaveLength(IMAGE_FETCH_MAX_IN_FLIGHT);
        const queued = fetchImageBlob("queued.png");
        expect(h.calls).toHaveLength(IMAGE_FETCH_MAX_IN_FLIGHT);
        h.calls[0].resolve(ok(blob()));
        // The slot frees in a microtask chain, then the queued read starts.
        await new Promise((r) => setTimeout(r, 0));
        expect(h.calls).toHaveLength(IMAGE_FETCH_MAX_IN_FLIGHT + 1);
        expect(h.calls[IMAGE_FETCH_MAX_IN_FLIGHT].path).toBe("queued.png");
        h.calls[IMAGE_FETCH_MAX_IN_FLIGHT].resolve(ok(blob()));
        await expect(queued).resolves.toBeInstanceOf(Blob);
    });

    it("does not retry a failed read from the cache", async () => {
        const failed = fetchImageBlob("bad.png");
        h.calls[0].reject(new Error("gone"));
        await expect(failed).rejects.toThrow("gone");
        const again = fetchImageBlob("bad.png");
        expect(h.calls).toHaveLength(2);
        h.calls[1].resolve(ok(blob()));
        await expect(again).resolves.toBeInstanceOf(Blob);
    });

    it("lets one caller stop waiting without failing the figures sharing its read", async () => {
        const ac = new AbortController();
        const gone = fetchImageBlob("a.png", { signal: ac.signal });
        const kept = fetchImageBlob("a.png", { signal: new AbortController().signal });
        expect(h.calls).toHaveLength(1);
        // The read is shared, so no caller's signal is attached to it.
        expect(h.calls[0].opts.signal).toBeUndefined();

        const stopped = expect(gone).rejects.toMatchObject({ name: "AbortError" });
        ac.abort();
        await stopped;

        h.calls[0].resolve(ok(blob()));
        await expect(kept).resolves.toBeInstanceOf(Blob);
        expect(h.calls).toHaveLength(1);
    });
});
