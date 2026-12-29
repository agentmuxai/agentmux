// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    draft: vi.fn(),
    meta: {} as Record<string, unknown>,
    restoreRefs: vi.fn(async (_refs: unknown[]) => {}),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AgentInputDraftCommand: (_client: unknown, d: { agent_id: string; text?: string }) => hub.draft(d.agent_id, d.text, d) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mos", () => ({
    makeORef: (_type: string, id: string) => id,
    getMuxObjectAtom: () => () => ({ meta: hub.meta }),
}));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("../attachments/attachment-draft", () => ({ getAttachmentDraft: () => ({ restoreRefs: hub.restoreRefs }) }));

import { forgetRefusedSend, refusedSendOf, rememberRefusedSend } from "../failure/refused-send";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { putBackUnsent, registerUnsentTaker, saveUnsent, takeUnsentForShutdown } from "./return-unsent";

const BLOCK = "block-shutdown";
const file = { id: "att-1", name: "a.png" } as any;

describe("what the pane holds at Shut down", () => {
    let unregister = () => {};
    /** What srv keeps as the agent's draft. */
    let kept = "";
    let keptFiles: any[] = [];
    const holds = (...messages: { text: string; attachments?: any[] }[]) => {
        let left = messages;
        unregister = registerUnsentTaker(BLOCK, () => left.splice(0));
    };
    beforeEach(() => {
        hub.meta = { agentId: "agent-1" };
        kept = "half typed";
        keptFiles = [];
        setComposerDraft(BLOCK, "");
        hub.restoreRefs.mockClear();
        hub.draft.mockReset().mockImplementation(async (_id: string, text?: string, d?: any) => {
            kept = text ?? kept;
            if (d?.add_files) keptFiles = [...keptFiles, ...d.add_files];
            const files = d?.take_files ? keptFiles.splice(0) : d?.add_files ? [...keptFiles] : undefined;
            return { text: kept, files };
        });
    });
    afterEach(() => {
        unregister();
        forgetRefusedSend(BLOCK);
    });

    it("goes behind what the message box has, in the order it was typed, once", async () => {
        rememberRefusedSend(BLOCK, { text: "typed signed out", attachments: [] });
        holds({ text: "held one" }, { text: "held two" });
        const unsent = takeUnsentForShutdown(BLOCK);
        kept += "\n\nsrv had it queued"; // srv adds its own while it shuts the agent down.

        expect(await saveUnsent(unsent)).toEqual({ returned_typed: 3, unsaved_typed: 0, returned_files: false, kept_files: false });

        expect(kept).toBe("half typed\n\nsrv had it queued\n\ntyped signed out\n\nheld one\n\nheld two");
        expect(refusedSendOf(BLOCK)).toBeUndefined();
        expect(takeUnsentForShutdown(BLOCK).messages).toEqual([]); // A second Shut down has nothing to add.
    });

    it("never holds AgentMux's own document", async () => {
        rememberRefusedSend(BLOCK, { text: "start-up document", attachments: [], system: true });
        expect(await saveUnsent(takeUnsentForShutdown(BLOCK))).toEqual({ returned_typed: 0, unsaved_typed: 0, returned_files: false, kept_files: false });
        expect(hub.draft).not.toHaveBeenCalled();
    });

    it("counts what could not be saved, and writes over nothing it could not read", async () => {
        hub.draft.mockReset().mockRejectedValue(new Error("srv is gone"));
        holds({ text: "held one" });
        expect(await saveUnsent(takeUnsentForShutdown(BLOCK))).toMatchObject({ returned_typed: 0, unsaved_typed: 1 });
        expect(hub.draft).toHaveBeenCalledTimes(1);
    });

    it("counts it when srv does not keep the draft, or the pane has no agent to keep it for", async () => {
        hub.draft.mockReset().mockResolvedValue({ text: null });
        holds({ text: "held one" });
        expect(await saveUnsent(takeUnsentForShutdown(BLOCK))).toMatchObject({ returned_typed: 0, unsaved_typed: 1 });
        unregister();
        hub.meta = {};
        holds({ text: "held two" });
        expect(await saveUnsent(takeUnsentForShutdown(BLOCK))).toMatchObject({ returned_typed: 0, unsaved_typed: 1 });
    });

    it("leaves out what would put the draft over the size srv keeps, and says so", async () => {
        holds({ text: "x".repeat(70_000) }, { text: "short" });
        expect(await saveUnsent(takeUnsentForShutdown(BLOCK))).toMatchObject({ returned_typed: 1, unsaved_typed: 1 });
        expect(kept).toBe("half typed\n\nshort");
    });

    it("keeps a message's files with the draft", async () => {
        holds({ text: "look at this", attachments: [file] });
        expect(await saveUnsent(takeUnsentForShutdown(BLOCK))).toMatchObject({ returned_typed: 1, returned_files: false, kept_files: true });
        expect(keptFiles).toEqual([file]);
    });

    it("keeps the files of a message that had no words, and writes no text for it", async () => {
        holds({ text: "", attachments: [file] });
        expect(await saveUnsent(takeUnsentForShutdown(BLOCK))).toMatchObject({ returned_typed: 0, returned_files: false, kept_files: true });
        expect(hub.draft).toHaveBeenCalledTimes(1);
        expect(kept).toBe("half typed");
    });

    it("says the files are not in the box when srv does not keep them, and counts the words that are", async () => {
        hub.draft.mockImplementation(async (_id: string, text?: string) => ({ text: (kept = text ?? kept) }));
        holds({ text: "look at this", attachments: [file] });
        expect(await saveUnsent(takeUnsentForShutdown(BLOCK))).toMatchObject({ returned_typed: 1, returned_files: true, kept_files: false });
    });

    it("leaves the files of a message that did not fit out too", async () => {
        holds({ text: "x".repeat(70_000), attachments: [file] }, { text: "short" });
        expect(await saveUnsent(takeUnsentForShutdown(BLOCK))).toMatchObject({ returned_typed: 1, unsaved_typed: 1, returned_files: true });
        expect(keptFiles).toEqual([]);
    });

    it("takes back out of the draft what a window that stays had put there", async () => {
        const other = { id: "att-2", name: "b.png" } as any;
        keptFiles = [other, file];
        await putBackUnsent(BLOCK, { agentId: null, messages: [{ text: "", attachments: [file], draftOf: "agent-1" }] });
        expect(hub.restoreRefs).toHaveBeenCalledWith([file, other]);
        expect(keptFiles).toEqual([]);
    });

    it("puts each file back once when several messages with files went to the same draft", async () => {
        const [one, two] = [file, { id: "att-2", name: "b.png" } as any];
        const older = { id: "att-3", name: "older.png" } as any;
        keptFiles = [older, one, two];
        await putBackUnsent(BLOCK, {
            agentId: null,
            messages: [
                { text: "first", attachments: [one], draftOf: "agent-1" },
                { text: "second", attachments: [two, one], draftOf: "agent-1" },
            ],
        });
        expect(hub.restoreRefs.mock.calls).toEqual([[[one, two, older]]]);
        expect(keptFiles).toEqual([]);
        expect(getComposerDraft(BLOCK)).toBe("first\n\nsecond");
    });

    it("goes back to the pane's own box while the files are still being looked up", async () => {
        hub.restoreRefs.mockImplementationOnce(() => new Promise<void>(() => {}));
        holds({ text: "held one", attachments: [file] });
        void putBackUnsent(BLOCK, takeUnsentForShutdown(BLOCK));
        await new Promise((r) => setTimeout(r, 5));
        expect(getComposerDraft(BLOCK)).toBe("held one");
    });

    it("goes back to the pane's own box, files too, when the shutdown does not happen", async () => {
        holds({ text: "held one", attachments: [file] });
        await putBackUnsent(BLOCK, takeUnsentForShutdown(BLOCK));
        expect(getComposerDraft(BLOCK)).toBe("held one");
        expect(hub.restoreRefs).toHaveBeenCalledWith([file]);
    });
});
