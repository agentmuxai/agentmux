// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A blob URL one surface made and another may show: who revokes it, and when.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { borrowMediaBlob, mediaShareKey, shareMediaBlob } from "./media-blob-share";

const key = mediaShareKey("D:/p/clip.mp4", "blk", "file");
let revoke: ReturnType<typeof vi.fn>;

beforeEach(() => {
    revoke = vi.fn();
    vi.stubGlobal("URL", Object.assign(URL, { revokeObjectURL: revoke }));
});
afterEach(() => vi.unstubAllGlobals());

describe("media-blob-share", () => {
    it("offers nothing that was not shared, and keys a file by pane, path and part", () => {
        expect(borrowMediaBlob(key)).toBeUndefined();
        expect(mediaShareKey("p", "a", "file")).not.toBe(mediaShareKey("p", "b", "file"));
        expect(mediaShareKey("p", "a", "file")).not.toBe(mediaShareKey("p", "a", "poster"));
    });

    it("revokes the URL when the owner is done and nobody holds it", () => {
        const retire = shareMediaBlob(key, "blob:1", 5);
        retire();
        expect(revoke).toHaveBeenCalledWith("blob:1");
        expect(borrowMediaBlob(key)).toBeUndefined();
    });

    it("keeps the URL for a borrower until the last one lets go, even after the owner is done", () => {
        const retire = shareMediaBlob(key, "blob:2", 7);
        const a = borrowMediaBlob(key)!;
        const b = borrowMediaBlob(key)!;
        expect(a.url).toBe("blob:2");
        expect(a.bytes).toBe(7);
        retire();
        expect(revoke).not.toHaveBeenCalled();
        a.release();
        a.release(); // twice is once
        expect(revoke).not.toHaveBeenCalled();
        b.release();
        expect(revoke).toHaveBeenCalledTimes(1);
    });

    it("does not revoke a URL a borrower lets go of while its owner still has it", () => {
        const retire = shareMediaBlob(key, "blob:3", 1);
        borrowMediaBlob(key)!.release();
        expect(revoke).not.toHaveBeenCalled();
        retire();
        expect(revoke).toHaveBeenCalledWith("blob:3");
    });

    it("lets a newer share of the same file replace the older one", () => {
        const first = shareMediaBlob(key, "blob:old", 1);
        shareMediaBlob(key, "blob:new", 2);
        expect(revoke).toHaveBeenCalledWith("blob:old");
        expect(borrowMediaBlob(key)?.url).toBe("blob:new");
        first(); // the old owner retiring again does not touch the new one
        expect(borrowMediaBlob(key)?.url).toBe("blob:new");
    });
});
