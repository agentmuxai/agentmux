// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What another party sends renders inert (spec 4.4): a raster image is drawn from a blob of the store's own thumbnail,
 * an SVG or anything else is a chip, and no file is opened by itself.
 */
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://x" }));
vi.mock("@/app/store/auth-headers", () => ({ authHeaders: () => ({}) }));
vi.mock("@/app/view/agent/attachments/attachment-url", () => ({
    useAttachmentUrl: (id: () => string | undefined) => () => (id() === "gone" ? null : `blob:thumb-of-${id()}`),
}));

import type { ChatAttachment } from "@/types/rpc/ChatAttachment";
import { ChatDraftTray, ChatMessageAttachments, attachmentPresentation, saveAttachment } from "./chat-attachment-view";
import { ChatAttachmentDrafts } from "./chat-attachments";

const att = (over: Partial<ChatAttachment>): ChatAttachment => ({ hash: "h", name: "a.png", mime: "image/png", size: 1234, kind: "image", ...over });

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
});

describe("attachmentPresentation", () => {
    it("draws only a raster image inline", () => {
        expect(attachmentPresentation(att({}))).toBe("inline");
        expect(attachmentPresentation(att({ mime: "image/jpeg" }))).toBe("inline");
        expect(attachmentPresentation(att({ kind: "file", mime: "application/pdf" }))).toBe("chip");
    });

    it("never draws an SVG inline, whatever it is called", () => {
        expect(attachmentPresentation(att({ mime: "image/svg+xml" }))).toBe("chip");
        expect(attachmentPresentation(att({ kind: "file", mime: "image/svg+xml", name: "logo.svg" }))).toBe("chip");
        expect(attachmentPresentation(att({ kind: "file", mime: "image/png", name: "looks-like.png" }))).toBe("chip"); // the store did not call it an image
    });
});

describe("ChatMessageAttachments", () => {
    it("shows a picture as an image of a blob, with its name as the alt text, and nothing fetched from a remote address", () => {
        const { container } = render(() => <ChatMessageAttachments attachments={[att({ hash: "abc" })]} />);
        const img = container.querySelector("img");
        expect(img?.getAttribute("src")).toBe("blob:thumb-of-abc");
        expect(img?.getAttribute("alt")).toBe("a.png");
        expect(container.querySelector("script, iframe, object, embed, a[href^='http']")).toBeNull();
    });

    it("shows an SVG and a document as chips with a save button, and no image", () => {
        const { container } = render(() => (
            <ChatMessageAttachments attachments={[att({ kind: "file", mime: "image/svg+xml", name: "logo.svg" }), att({ kind: "file", mime: "application/pdf", name: "spec.pdf", hash: "p" })]} />
        ));
        expect(container.querySelector("img")).toBeNull();
        expect(Array.from(container.querySelectorAll(".chat-attachment-name")).map((n) => n.textContent)).toEqual(["logo.svg", "spec.pdf"]);
        expect(container.querySelectorAll("button.chat-attachment-save")).toHaveLength(2);
        expect(container.querySelector("a")).toBeNull(); // nothing to open: a chip is not a link
    });

    it("says so when the store no longer has the picture, and draws nothing for a message with no files", () => {
        const gone = render(() => <ChatMessageAttachments attachments={[att({ hash: "gone" })]} />);
        expect(gone.container.querySelector("img")).toBeNull();
        expect(gone.container.querySelector(".chat-attachment-gone")).not.toBeNull();
        const none = render(() => <ChatMessageAttachments attachments={undefined} />);
        expect(none.container.querySelector(".chat-attachments")).toBeNull();
    });
});

describe("saveAttachment", () => {
    it("hands the bytes over as a download of no type, never navigating to them", async () => {
        const made: Blob[] = [];
        vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, blob: async () => new Blob(["<script>1</script>"], { type: "text/html" }) })));
        vi.stubGlobal("URL", { createObjectURL: (b: Blob) => (made.push(b), "blob:x"), revokeObjectURL: () => {} });
        const clicked: { href: string; download: string }[] = [];
        const real = document.createElement.bind(document);
        vi.spyOn(document, "createElement").mockImplementation(((tag: string) => {
            const el = real(tag);
            if (tag === "a") el.click = () => clicked.push({ href: (el as HTMLAnchorElement).href, download: (el as HTMLAnchorElement).download });
            return el;
        }) as typeof document.createElement);
        expect(await saveAttachment({ hash: "h", name: "page.html" })).toBe(true);
        expect(made[0].type).toBe("application/octet-stream");
        expect(clicked).toEqual([{ href: "blob:x", download: "page.html" }]);
    });

    it("says it could not when the store does not have the file", async () => {
        vi.stubGlobal("fetch", vi.fn(async () => ({ ok: false })));
        expect(await saveAttachment({ hash: "h", name: "x" })).toBe(false);
    });
});

describe("ChatDraftTray", () => {
    it("lists the waiting files with their state and takes one off", () => {
        const drafts = new ChatAttachmentDrafts(() => new Promise(() => {}));
        drafts.add("c", [{ name: "a.txt", size: 5 } as File]);
        const { container } = render(() => <ChatDraftTray conversation="c" drafts={drafts} />);
        expect(container.querySelector(".chat-attachment-name")?.textContent).toBe("a.txt");
        expect(container.querySelector(".chat-attachment-file")?.getAttribute("data-status")).toBe("uploading");
        (container.querySelector("button.chat-attachment-remove") as HTMLButtonElement).click();
        expect(container.querySelector(".chat-attachment-file")).toBeNull();
    });
});
