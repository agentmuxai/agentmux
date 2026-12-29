// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A send with files is cut off: srv cannot say what the files are until the connection is back. The words must not wait
 * for that, or a reload meanwhile loses them. The box, the tray and what they keep over a reload are the real ones.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ info: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AttachmentsInfoCommand: (...a: unknown[]) => hub.info(...a) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", async (original) => ({
    ...(await original<typeof import("@/app/store/mps")>()),
    onMuxEvent: () => () => {},
}));

const BLOCK = "cut-with-files";
const file = { id: "f1", name: "a.png" };

/** The page as it is after a load: modules start over, and only what was stored is there. */
async function page() {
    vi.resetModules();
    return {
        unconfirmed: await import("./unconfirmed-send"),
        box: await import("../reload-persistence"),
        tray: await import("../attachments/attachment-draft"),
    };
}

beforeEach(() => {
    sessionStorage.clear();
    hub.info.mockReset().mockImplementation(() => new Promise(() => {}));
});

describe("a send with files that is cut off", () => {
    it("has its words in the box at once, and both once after a reload before the reconnect", async () => {
        const before = await page();
        const draft = before.tray.getAttachmentDraft(BLOCK);
        before.unconfirmed.giveBackUnconfirmed({ blockId: BLOCK, model: { dispatchPane: () => {} } as any }, { id: "m1", text: "look at this", attachments: [file] });
        await vi.waitFor(() => expect(before.box.getComposerDraft(BLOCK)).toBe("look at this"));
        expect(draft.processingCount()).toBe(1);
        window.dispatchEvent(new Event("pagehide"));

        hub.info.mockImplementation(async () => ({ items: [{ id: "f1", name: "a.png", bytes: 10, kind: "image" }] }));
        const after = await page();
        const back = after.tray.getAttachmentDraft(BLOCK);
        await vi.waitFor(() => expect(back.refs()).toEqual([file]));
        expect(after.box.getComposerDraft(BLOCK)).toBe("look at this");
        expect(back.items()).toHaveLength(1);
    });
});
