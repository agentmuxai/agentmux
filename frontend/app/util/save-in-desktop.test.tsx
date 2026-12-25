// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An AgentMux window has no download handler, so a download link there saves nothing. In the desktop app, Export of
// a conversation and Save file in Chat ask where with the window's own save dialog, have srv write the file there,
// and say where it went or why not.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const pushed: any[] = [];
const exportCalls = vi.fn();
const saveAsCalls = vi.fn();

vi.mock("@/app/store/flash-notifications", async (original) => ({
    ...(await original<typeof import("@/app/store/flash-notifications")>()),
    pushNotification: (n: any) => pushed.push(n),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        SessionExportCommand: (_c: unknown, data: unknown) => exportCalls(data),
        AttachmentsSaveAsCommand: (_c: unknown, data: unknown) => saveAsCalls(data),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: vi.fn() }));
vi.mock("@/app/i18n/i18n", () => ({
    t: (key: string, vars?: Record<string, unknown>) =>
        vars ? `${key} ${Object.entries(vars).map(([k, v]) => `${k}=${v}`).join(" ")}` : key,
}));

import { saveAttachment } from "@/app/chat/chat-attachment-view";
import { makeTestHostApi } from "@/app/host/test-host";
import { exportSession } from "@/app/view/agent/session-actions";

let chosen: string | null = "/home/me/out.jsonl";
const dialog = vi.fn(async (_name: string) => chosen);
const clicks: string[] = [];

beforeEach(() => {
    pushed.length = 0;
    clicks.length = 0;
    chosen = "/home/me/out.jsonl";
    dialog.mockClear();
    exportCalls.mockReset().mockResolvedValue({ content: "", line_count: 2, byte_count: 8 });
    saveAsCalls.mockReset().mockResolvedValue(null);
    window.api = makeTestHostApi({ showSaveFileDialog: dialog }, { nativeDialogs: true });
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
        clicks.push(this.download);
    });
});

afterEach(() => {
    vi.restoreAllMocks();
    delete (window as any).api;
});

describe("saving a file from the desktop app", () => {
    it("exports a conversation to the path chosen in the window's save dialog, and says where", async () => {
        await exportSession("abcdef0123456789");
        expect(dialog).toHaveBeenCalledTimes(1);
        expect(dialog.mock.calls[0][0]).toMatch(/^session-abcdef01-\d+\.jsonl$/);
        expect(exportCalls).toHaveBeenCalledWith({ block_id: "abcdef0123456789", path: "/home/me/out.jsonl" });
        expect(clicks).toEqual([]);
        expect(pushed).toHaveLength(1);
        expect(pushed[0].message).toContain("/home/me/out.jsonl");
    });

    it("saves a Chat attachment to the chosen path, under its own name", async () => {
        chosen = "/home/me/page.html";
        expect(await saveAttachment({ hash: "h", name: "page.html" })).toBe(true);
        expect(dialog).toHaveBeenCalledWith("page.html");
        expect(saveAsCalls).toHaveBeenCalledWith({ id: "h", path: "/home/me/page.html" });
        expect(clicks).toEqual([]);
        expect(pushed[0].message).toContain("/home/me/page.html");
    });

    it("writes nothing and claims nothing when the dialog is closed", async () => {
        chosen = null;
        await exportSession("abcdef0123456789");
        expect(await saveAttachment({ hash: "h", name: "a.txt" })).toBe(false);
        expect(exportCalls).not.toHaveBeenCalled();
        expect(saveAsCalls).not.toHaveBeenCalled();
        expect(pushed).toEqual([]);
    });

    it("says why when the file can't be written or the dialog can't open", async () => {
        saveAsCalls.mockRejectedValue(new Error("disk is full"));
        expect(await saveAttachment({ hash: "h", name: "a.txt" })).toBe(false);
        expect(pushed[0].type).toBe("error");
        expect(pushed[0].message).toContain("disk is full");

        pushed.length = 0;
        dialog.mockRejectedValueOnce(new Error("no dialog"));
        await exportSession("abcdef0123456789");
        expect(exportCalls).not.toHaveBeenCalled();
        expect(pushed[0].type).toBe("error");
        expect(pushed[0].message).toContain("no dialog");
    });
});
