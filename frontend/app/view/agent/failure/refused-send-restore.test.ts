// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { afterEach, describe, expect, it, vi } from "vitest";

const restoreToComposer = vi.hoisted(() => vi.fn());
const restoreRefs = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("../composer-restore", () => ({ restoreToComposer }));
vi.mock("../attachments/attachment-draft", () => ({ getAttachmentDraft: () => ({ restoreRefs }) }));

import { forgetRefusedSend, refusedSendOf, rememberRefusedSend, takeKeptIfSending } from "./refused-send";
import { restoreRefusedAfterReload, restoreRefusedSend } from "./refused-send-restore";

afterEach(() => {
    forgetRefusedSend("b1");
    vi.clearAllMocks();
});

const att: AttachmentRef = { id: "a1", name: "plan.md" };

describe("restoreRefusedSend", () => {
    it("puts the refused text back in the composer and its attachments back in the tray, and forgets it", async () => {
        rememberRefusedSend("b1", { text: "are you there", attachments: [att] });
        await restoreRefusedSend("b1");
        expect(restoreToComposer).toHaveBeenCalledWith("b1", "are you there");
        expect(restoreRefs).toHaveBeenCalledWith([att]);
        expect(refusedSendOf("b1")).toBeUndefined();
    });

    it("gives the text back only once the tray holds the files, so a quick send takes them along", async () => {
        let filled: () => void = () => {};
        restoreRefs.mockImplementationOnce(() => new Promise<void>((resolve) => (filled = resolve)));
        rememberRefusedSend("b1", { text: "see the plan", attachments: [att] });
        const restoring = restoreRefusedSend("b1");
        await Promise.resolve();
        expect(restoreToComposer).not.toHaveBeenCalled();
        expect(refusedSendOf("b1")).toBeUndefined();
        filled();
        await restoring;
        expect(restoreToComposer).toHaveBeenCalledWith("b1", "see the plan");
    });

    it("does not hand AgentMux's own message to the composer, where the person would send it as theirs", async () => {
        rememberRefusedSend("b1", { text: "# Session Context", attachments: [], system: true });
        await restoreRefusedSend("b1");
        expect(restoreToComposer).not.toHaveBeenCalled();
        expect(refusedSendOf("b1")).toBeUndefined();
    });

    it("gives back only the person's words when AgentMux's document was refused before them", async () => {
        rememberRefusedSend("b1", { text: "# Session Context", attachments: [], system: true });
        rememberRefusedSend("b1", { text: "say ok", attachments: [] });
        await restoreRefusedSend("b1");
        expect(restoreToComposer).toHaveBeenCalledTimes(1);
        expect(restoreToComposer).toHaveBeenCalledWith("b1", "say ok");
        expect(refusedSendOf("b1")).toBeUndefined();
    });

    it("leaves the tray alone for a message with no attachments", async () => {
        rememberRefusedSend("b1", { text: "hello", attachments: [] });
        await restoreRefusedSend("b1");
        expect(restoreToComposer).toHaveBeenCalledWith("b1", "hello");
        expect(restoreRefs).not.toHaveBeenCalled();
    });

    it("does nothing when no message was refused, and restores a message only once", async () => {
        await restoreRefusedSend("b1");
        expect(restoreToComposer).not.toHaveBeenCalled();
        rememberRefusedSend("b1", { text: "hello", attachments: [] });
        await Promise.all([restoreRefusedSend("b1"), restoreRefusedSend("b1")]);
        expect(restoreToComposer).toHaveBeenCalledTimes(1);
    });
});

describe("restoreRefusedAfterReload", () => {
    /** The page as a reload leaves it: the module's memory is new, the session's storage is not. */
    async function reloaded() {
        vi.resetModules();
        const [restore, refused] = await Promise.all([import("./refused-send-restore"), import("./refused-send")]);
        return { ...restore, ...refused };
    }
    afterEach(() => sessionStorage.clear());

    it("puts a message that was refused before the reload back in the composer, once, with its files", async () => {
        rememberRefusedSend("b1", { text: "are you there", attachments: [att] });
        const page = await reloaded();
        expect(page.refusedSendOf("b1")).toBeUndefined();
        await page.restoreRefusedAfterReload("b1");
        expect(restoreRefs).toHaveBeenCalledWith([att]);
        expect(restoreToComposer).toHaveBeenCalledExactlyOnceWith("b1", "are you there");
        await page.restoreRefusedAfterReload("b1");
        await (await reloaded()).restoreRefusedAfterReload("b1");
        expect(restoreToComposer).toHaveBeenCalledTimes(1);
    });

    it("gives back nothing that was sent, restored or dropped before the reload", async () => {
        rememberRefusedSend("b1", { text: "sent again", attachments: [] });
        takeKeptIfSending("b1", "sent again", []);
        rememberRefusedSend("b2", { text: "dropped", attachments: [] });
        forgetRefusedSend("b2");
        const page = await reloaded();
        await page.restoreRefusedAfterReload("b1");
        await page.restoreRefusedAfterReload("b2");
        expect(restoreToComposer).not.toHaveBeenCalled();
    });

    it("leaves the message with its row when the pane is only mounted again", async () => {
        rememberRefusedSend("b1", { text: "are you there", attachments: [] });
        await restoreRefusedAfterReload("b1");
        expect(restoreToComposer).not.toHaveBeenCalled();
        expect(refusedSendOf("b1")?.text).toBe("are you there");
    });

    it("does not give back AgentMux's own document", async () => {
        rememberRefusedSend("b1", { text: "# Session Context", attachments: [], system: true });
        await (await reloaded()).restoreRefusedAfterReload("b1");
        expect(restoreToComposer).not.toHaveBeenCalled();
    });
});
