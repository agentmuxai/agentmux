// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A blob URL one surface made and another may show: who revokes it, and when.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { borrowMediaBlob, mediaShareKey, shareMediaBlob } from "./media-blob-share";

const key = mediaShareKey("D:/p/clip.mp4", "blk", "file");
let revoke: ReturnType<typeof vi.fn>;
/** The URL shared under `key` now, looked at without holding it. */
const peek = () => {
    const held = borrowMediaBlob(key);
    held?.release();
    return held?.url;
};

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

    it("lets a newer share of the same file take the name, and leaves the older URL to its own player", () => {
        const first = shareMediaBlob(key, "blob:old", 1);
        const second = shareMediaBlob(key, "blob:new", 2);
        // The older player still shows its URL: nothing revokes it for the newer one.
        expect(revoke).not.toHaveBeenCalled();
        expect(peek()).toBe("blob:new");
        first(); // its own player is done with it
        expect(revoke).toHaveBeenCalledWith("blob:old");
        expect(peek()).toBe("blob:new"); // and that does not touch the newer one
        second();
        expect(revoke).toHaveBeenCalledWith("blob:new");
    });

    it("keeps an older share's URL for a borrower of it when a newer share took the name", () => {
        const first = shareMediaBlob(key, "blob:old", 1);
        const held = borrowMediaBlob(key)!;
        shareMediaBlob(key, "blob:new", 2);
        first();
        expect(revoke).not.toHaveBeenCalled();
        held.release();
        expect(revoke).toHaveBeenCalledWith("blob:old");
    });
});
