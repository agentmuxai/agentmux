// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { ChatAttachmentDrafts, MAX_FILE_BYTES, MAX_FILES, MAX_TOTAL_BYTES, nameOf, refusalOf, type DraftFile } from "./chat-attachments";

const file = (name: string, size = 10): File => ({ name, size }) as File;

/** An upload the test settles by hand. */
function controlled() {
    const calls: { name: string; ok: (id: string) => void; fail: (e: Error) => void }[] = [];
    const upload = (_f: File, name: string) =>
        new Promise<{ id: string }>((resolve, reject) => calls.push({ name, ok: (id) => resolve({ id }), fail: reject }));
    return { calls, drafts: new ChatAttachmentDrafts(upload) };
}

const tick = () => new Promise((r) => setTimeout(r, 0));

describe("limits", () => {
    const have = (n: number, size = 1): DraftFile[] => Array.from({ length: n }, (_, i) => ({ key: `k${i}`, name: "f", size, status: "ready" }));

    it("says no before a long upload: too many, too big, too much together", () => {
        expect(refusalOf(file("a"), have(MAX_FILES))).toBe("count");
        expect(refusalOf(file("a", MAX_FILE_BYTES + 1), [])).toBe("size");
        expect(refusalOf(file("a", MAX_FILE_BYTES), have(2, MAX_FILE_BYTES))).toBe("total");
        expect(MAX_TOTAL_BYTES).toBe(2 * MAX_FILE_BYTES);
        expect(refusalOf(file("a", MAX_FILE_BYTES), have(1, MAX_FILE_BYTES))).toBeNull();
    });

    it("names a pasted bitmap that has no name", () => {
        expect(nameOf(file("  "))).toBe("Pasted file");
        expect(nameOf(file("shot.png"))).toBe("shot.png");
    });
});

describe("ChatAttachmentDrafts", () => {
    it("shows a file as uploading, then ready with the hash the store gave", async () => {
        const { calls, drafts } = controlled();
        drafts.add("c", [file("a.png")]);
        expect(drafts.files("c").map((f) => f.status)).toEqual(["uploading"]);
        calls[0].ok("h1");
        await tick();
        expect(drafts.files("c")).toMatchObject([{ name: "a.png", status: "ready", hash: "h1" }]);
        expect(drafts.count("other")).toBe(0);
    });

    it("keeps a failed upload on its chip with why, and does not send it", async () => {
        const { calls, drafts } = controlled();
        drafts.add("c", [file("a.png"), file("b.png")]);
        calls[0].fail(new Error("The image is larger than the limit."));
        calls[1].ok("h2");
        await tick();
        expect(drafts.files("c")[0]).toMatchObject({ status: "error", error: "The image is larger than the limit." });
        const taken = drafts.take("c");
        expect(taken.refs).toEqual([{ hash: "h2", name: "b.png" }]);
        expect(drafts.files("c").map((f) => f.name)).toEqual(["a.png"]);
    });

    it("takes nothing while a file is still uploading", async () => {
        const { calls, drafts } = controlled();
        drafts.add("c", [file("a.png"), file("b.png")]);
        calls[0].ok("h1");
        await tick();
        const taken = drafts.take("c");
        expect(taken).toMatchObject({ refs: [], uploading: true });
        expect(drafts.count("c")).toBe(2);
    });

    it("puts the files back when the message was refused", async () => {
        const { calls, drafts } = controlled();
        drafts.add("c", [file("a.png")]);
        calls[0].ok("h1");
        await tick();
        const taken = drafts.take("c");
        expect(drafts.count("c")).toBe(0);
        taken.restore();
        expect(drafts.files("c")).toMatchObject([{ name: "a.png", hash: "h1" }]);
    });

    it("refuses what is over the limits and still takes the rest", () => {
        const { drafts } = controlled();
        const refused = drafts.add("c", [file("big.bin", MAX_FILE_BYTES + 1), file("ok.txt")]);
        expect(refused.map((r) => [r.file.name, r.why])).toEqual([["big.bin", "size"]]);
        expect(drafts.files("c").map((f) => f.name)).toEqual(["ok.txt"]);
    });

    it("keeps each conversation's draft apart, and a removed chip is gone", () => {
        const { drafts } = controlled();
        drafts.add("a", [file("x.txt")]);
        drafts.add("b", [file("y.txt")]);
        drafts.remove("a", drafts.files("a")[0].key);
        expect(drafts.count("a")).toBe(0);
        expect(drafts.count("b")).toBe(1);
    });
});
