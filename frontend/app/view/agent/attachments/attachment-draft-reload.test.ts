// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { CONNECTION_LOST } from "@/app/store/connection-lost";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AttachmentInfo } from "@/types/rpc/AttachmentInfo";

const hub = vi.hoisted(() => ({
    ingest: vi.fn(),
    cancel: vi.fn(),
    info: vi.fn(),
    toast: vi.fn(),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AttachmentsIngestCommand: (...a: unknown[]) => hub.ingest(...a),
        AttachmentsCancelCommand: (...a: unknown[]) => hub.cancel(...a),
        AttachmentsInfoCommand: (...a: unknown[]) => hub.info(...a),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", async () => {
    const { isNoPayloadMuxEvent } = await vi.importActual<typeof import("@/app/store/mps-events.generated")>("@/app/store/mps-events.generated");
    const mock = { muxEventSubscribe: () => () => {} };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); else if (isNoPayloadMuxEvent(eventType)) handler(null, e); } } as any);
    return { ...mock, onMuxEvent };
});
vi.mock("@/app/store/global", () => ({
    MOS: { makeORef: (t: string, id: string) => `${t}:${id}` },
    pushNotification: (n: unknown) => hub.toast(n),
}));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ getAuthKey: () => "k" }) }));
vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://x" }));

import type { AttachmentRef } from "@/types/rpc/AttachmentRef";

const info = (id: string): AttachmentInfo => ({
    id,
    name: "",
    mime: "image/png",
    bytes: 10,
    width: 10,
    height: 10,
    send_mime: "image/png",
    send_bytes: 10,
    send_width: 10,
    send_height: 10,
    first_frame_only: false,
    kind: "image",
    text_bytes: 0,
    macros: false,
});

// A reload starts the module over: `vi.resetModules` plus a fresh import.
async function freshModule() {
    vi.resetModules();
    return import("./attachment-draft");
}

describe("attachment draft across a reload", () => {
    beforeEach(() => {
        sessionStorage.clear();
        hub.info.mockReset().mockImplementation(async (_c: unknown, req: { ids: string[] }) => ({
            items: req.ids.filter((id) => id !== "gone").map(info),
        }));
    });

    it("stores the ready attachments and brings them back, in order", async () => {
        const before = await freshModule();
        const refs: AttachmentRef[] = [
            { id: "a1", name: "one.png" },
            { id: "a2", name: "two.png" },
        ];
        await before.getAttachmentDraft("b1").restoreRefs(refs);
        expect(JSON.parse(sessionStorage.getItem("agentmux:attachment-draft:b1")!)).toEqual(refs);

        const after = await freshModule();
        const draft = after.getAttachmentDraft("b1");
        await vi.waitFor(() => expect(draft.readyItems().map((i) => i.name)).toEqual(["one.png", "two.png"]));
        // The box alone has srv wait for files still being carried over, and allows the call longer than the usual 5 s.
        expect(hub.info).toHaveBeenLastCalledWith(expect.anything(), { ids: ["a1", "a2"], wait_for_carried: true }, { timeout: 120_000 });
    });

    it("a file the store no longer has comes back as an error tile, and isn't stored again", async () => {
        sessionStorage.setItem("agentmux:attachment-draft:b1", JSON.stringify([{ id: "gone", name: "old.png" }, { id: "a1", name: "one.png" }]));
        const { getAttachmentDraft } = await freshModule();
        const draft = getAttachmentDraft("b1");
        await vi.waitFor(() => expect([draft.items().length, draft.processingCount()]).toEqual([2, 0]));
        expect(draft.items()[0]).toMatchObject({ name: "old.png", status: "error" });
        expect(JSON.parse(sessionStorage.getItem("agentmux:attachment-draft:b1")!)).toEqual([{ id: "a1", name: "one.png" }]);
    });

    it("a reload while the files are still being looked up keeps them", async () => {
        sessionStorage.setItem("agentmux:attachment-draft:b1", JSON.stringify([{ id: "a1", name: "one.png" }]));
        hub.info.mockImplementationOnce(() => new Promise(() => {}));
        const before = await freshModule();
        before.getAttachmentDraft("b1");
        expect(before.saveAllAttachmentDrafts()).toBe(true);

        const after = await freshModule();
        const draft = after.getAttachmentDraft("b1");
        await vi.waitFor(() => expect(draft.refs()).toEqual([{ id: "a1", name: "one.png" }]));
    });

    it("a reload right after the pane changes back to an agent keeps that agent's files", async () => {
        const before = await freshModule();
        const first = before.getAttachmentDraft("b1");
        await first.restoreRefs([{ id: "a1", name: "one.png" }]);
        first.handOver("agent-a", "agent-b");
        hub.info.mockImplementationOnce(() => new Promise(() => {}));
        first.handOver("agent-b", "agent-a");

        const after = await freshModule();
        const draft = after.getAttachmentDraft("b1");
        await vi.waitFor(() => expect(draft.refs()).toEqual([{ id: "a1", name: "one.png" }]));
    });

    it("a send clears what's stored", async () => {
        const { getAttachmentDraft } = await freshModule();
        const draft = getAttachmentDraft("b1");
        await draft.restoreRefs([{ id: "a1", name: "one.png" }]);
        draft.clearAfterSend();
        expect(sessionStorage.getItem("agentmux:attachment-draft:b1")).toBeNull();
    });

    it("nothing stored, nothing asked", async () => {
        const { getAttachmentDraft } = await freshModule();
        getAttachmentDraft("b1");
        expect(hub.info).not.toHaveBeenCalled();
    });
});

describe("attachment draft when the pane changes agents", () => {
    beforeEach(() => {
        sessionStorage.clear();
        hub.info.mockReset().mockImplementation(async (_c: unknown, req: { ids: string[] }) => ({ items: req.ids.map(info) }));
    });

    it("keeps files with their agent when the pane changes again before they are back", async () => {
        const { AttachmentDraft } = await freshModule();
        const draft = new AttachmentDraft("b2");
        await draft.restoreRefs([{ id: "a1", name: "a.png" }]);
        draft.handOver("agent-a", "agent-b");

        let answer: (v: unknown) => void = () => {};
        hub.info.mockImplementationOnce(() => new Promise((resolve) => (answer = resolve)));
        draft.handOver("agent-b", "agent-a");
        draft.handOver("agent-a", "agent-c");
        answer({ items: [info("a1")] });
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(draft.refs()).toEqual([]);

        draft.handOver("agent-c", "agent-a");
        await vi.waitFor(() => expect(draft.refs()).toEqual([{ id: "a1", name: "a.png" }]));
    });
});

describe("files on their way back to the tray", () => {
    const one = { id: "a1", name: "one.png" };
    let answer: (v: unknown) => void;
    const silent = () => hub.info.mockImplementation(() => new Promise((resolve) => (answer = resolve)));
    const stored = (block: string) => JSON.parse(sessionStorage.getItem(`agentmux:attachment-draft:${block}`) ?? "null");

    beforeEach(() => {
        sessionStorage.clear();
        hub.info.mockReset();
        silent();
    });

    it("show as being processed, so a send waits for them", async () => {
        const { AttachmentDraft } = await freshModule();
        const draft = new AttachmentDraft("b3");
        const back = draft.restoreRefs([one]);
        expect(draft.processingCount()).toBe(1);
        // Nothing is uploading: no bar with a Cancel that would drop them.
        expect(draft.progress().count).toBe(0);
        expect(draft.refs()).toEqual([]);
        answer({ items: [info("a1")] });
        await back;
        expect(draft.processingCount()).toBe(0);
        expect(draft.refs()).toEqual([one]);
    });

    it("are there once, however often they are asked for", async () => {
        const { AttachmentDraft } = await freshModule();
        const draft = new AttachmentDraft("b3");
        void draft.restoreRefs([one]);
        void draft.restoreRefs([one, one]);
        expect(draft.items()).toHaveLength(1);
        answer({ items: [info("a1")] });
        await vi.waitFor(() => expect(draft.refs()).toEqual([one]));
        await draft.restoreRefs([one]);
        expect(draft.refs()).toEqual([one]);
        expect(hub.info).toHaveBeenCalledTimes(1);
    });

    it("are looked up again when the connection takes the question", async () => {
        hub.info.mockReset().mockRejectedValueOnce(new Error(CONNECTION_LOST)).mockResolvedValue({ items: [info("a1")] });
        const { AttachmentDraft } = await freshModule();
        const draft = new AttachmentDraft("b3");
        await draft.restoreRefs([one]);
        expect(draft.refs()).toEqual([one]);
        expect(hub.info).toHaveBeenCalledTimes(2);
    });

    it.each(["remove", "removeAll"] as const)("stay out after %s, also over a reload", async (how) => {
        const { AttachmentDraft } = await freshModule();
        const draft = new AttachmentDraft("b3");
        const back = draft.restoreRefs([one]);
        if (how === "remove") draft.remove(draft.items()[0].key);
        else draft.removeAll();
        expect(stored("b3")).toBeNull();
        answer({ items: [info("a1")] });
        await back;
        expect(draft.items()).toEqual([]);
        expect(stored("b3")).toBeNull();
    });

    it("stay when what is uploading is cancelled", async () => {
        const { AttachmentDraft } = await freshModule();
        const draft = new AttachmentDraft("b3");
        const back = draft.restoreRefs([one]);
        draft.cancel();
        expect(draft.processingCount()).toBe(1);
        expect(stored("b3")).toEqual([one]);
        answer({ items: [info("a1")] });
        await back;
        expect(draft.refs()).toEqual([one]);
    });

    it("come back with Undo to the place they had, which is the number the agent gets", async () => {
        const two = { id: "a2", name: "two.png" };
        const { AttachmentDraft } = await freshModule();
        const draft = new AttachmentDraft("b3");
        void draft.restoreRefs([one]);
        const first = answer;
        void draft.restoreRefs([two]);
        answer({ items: [info("a2")] });
        await vi.waitFor(() => expect(draft.refs()).toEqual([two]));
        draft.restore([draft.remove(draft.items()[0].key)!]);
        expect(draft.items().map((i) => i.name)).toEqual(["one.png", "two.png"]);
        first({ items: [info("a1")] });
        answer({ items: [info("a1")] });
        await vi.waitFor(() => expect(draft.refs()).toEqual([one, two]));
        expect(stored("b3")).toEqual([one, two]);
    });

    it("come back with Undo", async () => {
        const { AttachmentDraft } = await freshModule();
        const draft = new AttachmentDraft("b3");
        void draft.restoreRefs([one]);
        draft.restore([draft.remove(draft.items()[0].key)!]);
        answer({ items: [info("a1")] });
        await vi.waitFor(() => expect(draft.refs()).toEqual([one]));
    });
});
