// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The shared image-bytes cache: one fetch per file, at most IMAGE_FETCH_MAX_IN_FLIGHT at once, and a later mount or a
 * re-opened document served from the cache. The per-image layout cost is the other half
 * (docs/specs/SPEC_MARKDOWN_IMAGE_LOAD_2026_12_10.md); this file pins the fetch side.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ calls: [] as { path: string; resolve: (b: Blob) => void; reject: (e: unknown) => void }[] }));

vi.mock("./local-media", () => ({
    fetchMediaBlob: (path: string) =>
        new Promise<Blob>((resolve, reject) => {
            h.calls.push({ path, resolve, reject });
        }),
    MediaTooLargeError: class MediaTooLargeError extends Error {
        size = 0;
    },
}));

import { __resetImageBlobCache, IMAGE_FETCH_MAX_IN_FLIGHT, fetchImageBlob } from "./markdown-media-images";

const blob = (n = 1) => new Blob([new Uint8Array(n)]);

beforeEach(() => {
    __resetImageBlobCache();
    h.calls.length = 0;
});

describe("fetchImageBlob", () => {
    it("fetches a path once while it is in flight, and serves it from the cache after", async () => {
        const a = fetchImageBlob("a.png");
        const b = fetchImageBlob("a.png");
        expect(h.calls).toHaveLength(1);
        h.calls[0].resolve(blob());
        await expect(a).resolves.toBe(await b);
        await fetchImageBlob("a.png");
        expect(h.calls).toHaveLength(1);
    });

    it("keeps at most IMAGE_FETCH_MAX_IN_FLIGHT reads going, and starts the queued one when one ends", async () => {
        for (let i = 0; i < IMAGE_FETCH_MAX_IN_FLIGHT; i++) fetchImageBlob(`p${i}.png`);
        expect(h.calls).toHaveLength(IMAGE_FETCH_MAX_IN_FLIGHT);
        const queued = fetchImageBlob("queued.png");
        expect(h.calls).toHaveLength(IMAGE_FETCH_MAX_IN_FLIGHT);
        h.calls[0].resolve(blob());
        // The slot frees in a microtask chain, then the queued read starts.
        await new Promise((r) => setTimeout(r, 0));
        expect(h.calls).toHaveLength(IMAGE_FETCH_MAX_IN_FLIGHT + 1);
        expect(h.calls[IMAGE_FETCH_MAX_IN_FLIGHT].path).toBe("queued.png");
        h.calls[IMAGE_FETCH_MAX_IN_FLIGHT].resolve(blob());
        await expect(queued).resolves.toBeInstanceOf(Blob);
    });

    it("does not retry a failed read from the cache", async () => {
        const failed = fetchImageBlob("bad.png");
        h.calls[0].reject(new Error("gone"));
        await expect(failed).rejects.toThrow("gone");
        const again = fetchImageBlob("bad.png");
        expect(h.calls).toHaveLength(2);
        h.calls[1].resolve(blob());
        await expect(again).resolves.toBeInstanceOf(Blob);
    });
});
