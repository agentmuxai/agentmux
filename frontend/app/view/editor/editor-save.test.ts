// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";
import { saveScratchAs, saveTab, saveUnsavedTabs, type SaveHost } from "./editor-save";
import { RpcApi } from "@/app/store/rpc-api";
import { dispatch, snapshot, type EditorTab } from "@/app/store/editor-pane-state-store";
import { MessageTooLargeError } from "@/app/store/message-too-large";

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        WriteEditorFileCommand: vi.fn(),
        MoveScratchFileCommand: vi.fn(),
    },
}));

vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: {},
}));

vi.mock("@/app/store/editor-pane-state-store", () => ({
    dispatch: vi.fn(),
    snapshot: vi.fn(),
}));

function createMockTab(overrides: Partial<EditorTab> = {}): EditorTab {
    return {
        id: "tab-1",
        filePath: "/workspace/src/index.ts",
        dirty: true,
        contentLoaded: true,
        readOnly: false,
        viewer: "text",
        isScratch: false,
        ...overrides,
    } as EditorTab;
}

function createMockHost(tab: EditorTab | null = createMockTab(), textContent = "hello world"): {
    host: SaveHost;
    currentText: () => string | undefined;
    setText: (t: string | undefined) => void;
} {
    let text = textContent;
    const host: SaveHost = {
        blockId: "block-edit-1",
        activeTab: vi.fn(() => tab),
        text: vi.fn(() => text),
        on: vi.fn(() => ({})),
        encodingFor: vi.fn(() => ({ encoding: "utf-8", bom: "none", line_ending: "lf" })),
        decodedWithErrors: vi.fn(() => false),
        diskConflicts: {
            guardSave: vi.fn().mockResolvedValue(true),
            forget: vi.fn(),
            has: vi.fn().mockReturnValue(false),
        } as any,
        report: vi.fn(),
        showSaved: vi.fn().mockResolvedValue(undefined),
    };
    return {
        host,
        currentText: () => text,
        setText: (t) => {
            text = t as string;
        },
    };
}

describe("saveTab", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(RpcApi.WriteEditorFileCommand).mockResolvedValue({} as any);
    });

    it("does nothing if there is no active tab or tab is readOnly", async () => {
        const { host } = createMockHost(null);
        await saveTab(host);
        expect(RpcApi.WriteEditorFileCommand).not.toHaveBeenCalled();

        const readOnlyTab = createMockTab({ readOnly: true });
        const { host: hostReadOnly } = createMockHost(readOnlyTab);
        await saveTab(hostReadOnly);
        expect(RpcApi.WriteEditorFileCommand).not.toHaveBeenCalled();
    });

    it("does nothing if tab viewer is not text (e.g. image or hex)", async () => {
        const imageTab = createMockTab({ viewer: "image" });
        const { host } = createMockHost(imageTab);
        await saveTab(host);
        expect(RpcApi.WriteEditorFileCommand).not.toHaveBeenCalled();

        const hexTab = createMockTab({ viewer: "hex" as any });
        const { host: hostHex } = createMockHost(hexTab);
        await saveTab(hostHex);
        expect(RpcApi.WriteEditorFileCommand).not.toHaveBeenCalled();
    });

    it("reports an error and refuses to save if file is not loaded or has no text", async () => {
        const unloadedTab = createMockTab({ contentLoaded: false });
        const { host: hostUnloaded } = createMockHost(unloadedTab, "hello");
        await saveTab(hostUnloaded);
        expect(RpcApi.WriteEditorFileCommand).not.toHaveBeenCalled();
        expect(hostUnloaded.report).toHaveBeenCalledWith("Save", expect.any(Error));

        const loadedTab = createMockTab({ contentLoaded: true });
        const { host: hostNoText, setText } = createMockHost(loadedTab);
        setText(undefined);
        await saveTab(hostNoText);
        expect(RpcApi.WriteEditorFileCommand).not.toHaveBeenCalled();
        expect(hostNoText.report).toHaveBeenCalledWith("Save", expect.any(Error));
    });

    it("stops and does not write if disk conflict guard rejects save, unless overwrite is true", async () => {
        const tab = createMockTab();
        const { host } = createMockHost(tab);
        vi.mocked(host.diskConflicts.guardSave).mockResolvedValue(false);

        // Without overwrite: blocked
        await saveTab(host);
        expect(host.diskConflicts.guardSave).toHaveBeenCalledWith(tab);
        expect(RpcApi.WriteEditorFileCommand).not.toHaveBeenCalled();

        // With overwrite: bypasses guard
        await saveTab(host, { overwrite: true });
        expect(RpcApi.WriteEditorFileCommand).toHaveBeenCalled();
    });

    it("refuses to save and marks load failed when decodedWithErrors is true", async () => {
        const tab = createMockTab();
        const { host } = createMockHost(tab);
        vi.mocked(host.decodedWithErrors).mockReturnValue(true);

        await saveTab(host);

        expect(RpcApi.WriteEditorFileCommand).not.toHaveBeenCalled();
        expect(dispatch).toHaveBeenCalledWith("block-edit-1", {
            type: "TabContentLoadFailed",
            tabId: tab.id,
            error: expect.any(String),
            source: "system",
        });
    });

    it("writes file content, clears dirty mark, forgets disk conflict, and records hash", async () => {
        const tab = createMockTab({ filePath: "/workspace/src/app.ts" });
        const { host } = createMockHost(tab, "const a = 1;");

        await saveTab(host);

        expect(RpcApi.WriteEditorFileCommand).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({
                path: "/workspace/src/app.ts",
                content: "const a = 1;",
                encoding: "utf-8",
            }),
            undefined
        );
        expect(dispatch).toHaveBeenCalledWith("block-edit-1", {
            type: "ClearDirty",
            tabId: tab.id,
            source: "system",
        });
        expect(host.diskConflicts.forget).toHaveBeenCalledWith(tab.id);
        expect(dispatch).toHaveBeenCalledWith("block-edit-1", {
            type: "TabContentLoaded",
            tabId: tab.id,
            contentHash: expect.any(String),
            readOnly: false,
            source: "system",
        });
    });

    it("uses 180s timeout when remote connection is present", async () => {
        const tab = createMockTab();
        const { host } = createMockHost(tab);
        vi.mocked(host.on).mockReturnValue({ connection: "ssh://server" });

        await saveTab(host);

        expect(RpcApi.WriteEditorFileCommand).toHaveBeenCalledWith(
            expect.anything(),
            expect.anything(),
            { timeout: 180_000 }
        );
    });

    it("does NOT clear dirty mark if text was typed while save was under way", async () => {
        const tab = createMockTab();
        const { host, setText } = createMockHost(tab, "initial text");

        vi.mocked(RpcApi.WriteEditorFileCommand).mockImplementationOnce(async () => {
            // User types more characters during the RPC round-trip
            setText("initial text with edits typed while writing");
            return {} as any;
        });

        await saveTab(host);

        expect(RpcApi.WriteEditorFileCommand).toHaveBeenCalled();
        expect(dispatch).not.toHaveBeenCalledWith(
            "block-edit-1",
            expect.objectContaining({ type: "ClearDirty" })
        );
    });

    it("dispatches TabContentLoadFailed when save fails or message is too large, without ClearDirty or forget", async () => {
        const tab = createMockTab();
        const { host } = createMockHost(tab);

        // General failure
        vi.mocked(RpcApi.WriteEditorFileCommand).mockRejectedValueOnce(new Error("Permission denied"));
        await saveTab(host);
        expect(dispatch).toHaveBeenCalledWith("block-edit-1", {
            type: "TabContentLoadFailed",
            tabId: tab.id,
            error: expect.stringContaining("Permission denied"),
            source: "system",
        });
        expect(dispatch).not.toHaveBeenCalledWith("block-edit-1", expect.objectContaining({ type: "ClearDirty" }));
        expect(host.diskConflicts.forget).not.toHaveBeenCalled();

        // Too large failure
        vi.clearAllMocks();
        vi.mocked(RpcApi.WriteEditorFileCommand).mockRejectedValueOnce(new Error(`Payload exceeded: ${MessageTooLargeError}`));
        await saveTab(host);
        expect(dispatch).toHaveBeenCalledWith("block-edit-1", {
            type: "TabContentLoadFailed",
            tabId: tab.id,
            error: "This file is too large to save here. Your changes are still in this tab.",
            source: "system",
        });
        expect(dispatch).not.toHaveBeenCalledWith("block-edit-1", expect.objectContaining({ type: "ClearDirty" }));
        expect(host.diskConflicts.forget).not.toHaveBeenCalled();
    });

    it("two saves close together: first writes v1, second v2; no ClearDirty after first answers, one after second", async () => {
        const tab = createMockTab();
        const { host, setText } = createMockHost(tab, "v1");

        let resolveFirstWrite: any;
        const firstWritePromise = new Promise((res) => { resolveFirstWrite = res; });
        let resolveSecondWrite: any;
        const secondWritePromise = new Promise((res) => { resolveSecondWrite = res; });

        vi.mocked(RpcApi.WriteEditorFileCommand)
            .mockImplementationOnce(() => firstWritePromise as any)
            .mockImplementationOnce(() => secondWritePromise as any);

        const save1 = saveTab(host);
        // Wait until first write has been initiated with "v1"
        while (vi.mocked(RpcApi.WriteEditorFileCommand).mock.calls.length === 0) {
            await Promise.resolve();
        }

        // While save1 is in flight, user types v2 and triggers save2
        setText("v2");
        const save2 = saveTab(host);
        while (vi.mocked(RpcApi.WriteEditorFileCommand).mock.calls.length === 1) {
            await Promise.resolve();
        }

        // First write completes; host.text is now "v2", so save1 does NOT clear dirty
        resolveFirstWrite({});
        await save1;

        expect(dispatch).not.toHaveBeenCalledWith("block-edit-1", expect.objectContaining({ type: "ClearDirty" }));

        // Second write completes; host.text is still "v2", so save2 clears dirty
        resolveSecondWrite({});
        await save2;

        expect(RpcApi.WriteEditorFileCommand).toHaveBeenCalledTimes(2);
        expect(vi.mocked(RpcApi.WriteEditorFileCommand).mock.calls[0][1].content).toBe("v1");
        expect(vi.mocked(RpcApi.WriteEditorFileCommand).mock.calls[1][1].content).toBe("v2");
        expect(dispatch).toHaveBeenCalledWith("block-edit-1", expect.objectContaining({ type: "ClearDirty" }));
    });
});

describe("saveUnsavedTabs", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(RpcApi.WriteEditorFileCommand).mockResolvedValue({} as any);
    });

    it("returns null when no tabs are dirty", async () => {
        const { host } = createMockHost();
        vi.mocked(snapshot).mockReturnValue({ tabs: [] } as any);
        const show = vi.fn();

        const res = await saveUnsavedTabs(host, show);
        expect(res).toBeNull();
        expect(show).not.toHaveBeenCalled();
    });

    it("returns null safely when snapshot is undefined", async () => {
        const { host } = createMockHost();
        vi.mocked(snapshot).mockReturnValue(undefined);
        const show = vi.fn();

        const res = await saveUnsavedTabs(host, show);
        expect(res).toBeNull();
        expect(show).not.toHaveBeenCalled();
    });

    it("saves dirty non-scratch tabs and leaves untitled scratch tabs alone", async () => {
        const tab1 = createMockTab({ id: "t1", filePath: "/workspace/t1.ts", dirty: true, isScratch: false });
        const scratch = createMockTab({ id: "t2", filePath: "/tmp/scratch-2.txt", dirty: true, isScratch: true });
        const { host } = createMockHost();

        // Initially both dirty, after saveTab on t1 only scratch remains dirty
        vi.mocked(snapshot)
            .mockReturnValueOnce({ tabs: [tab1, scratch] } as any)
            .mockReturnValue({ tabs: [scratch] } as any);

        const show = vi.fn();
        const res = await saveUnsavedTabs(host, show);

        expect(vi.mocked(RpcApi.WriteEditorFileCommand).mock.calls.map((c) => c[1].path)).toEqual(["/workspace/t1.ts"]);
        expect(show).toHaveBeenCalledWith(scratch.id);
        expect(res).toBe("scratch-2.txt has no name yet: keep editing, then save it.");
    });

    it("reports changed on disk conflict when dirty tab cannot be saved", async () => {
        const tab = createMockTab({ id: "t1", filePath: "/workspace/t1.ts", dirty: true, isScratch: false });
        const { host } = createMockHost();

        vi.mocked(snapshot).mockReturnValue({ tabs: [tab] } as any);
        vi.mocked(host.diskConflicts.guardSave).mockResolvedValue(false);
        vi.mocked(host.diskConflicts.has).mockReturnValue(true);

        const show = vi.fn();
        const res = await saveUnsavedTabs(host, show);

        expect(show).toHaveBeenCalledWith(tab.id);
        expect(res).toBe("t1.ts changed on disk: choose which version to keep.");
    });

    it("reports notSaved with tab loadError when saving left a tab dirty", async () => {
        const tab = createMockTab({ id: "t1", filePath: "/workspace/t1.ts", dirty: true, isScratch: false, loadError: "EACCES: permission denied" });
        const { host } = createMockHost();

        vi.mocked(snapshot).mockReturnValue({ tabs: [tab] } as any);
        vi.mocked(RpcApi.WriteEditorFileCommand).mockRejectedValue(new Error("EACCES"));

        const show = vi.fn();
        const res = await saveUnsavedTabs(host, show);

        expect(show).toHaveBeenCalledWith(tab.id);
        expect(res).toBe("t1.ts wasn't saved. EACCES: permission denied");
    });

    it("reports notSaved with trimmed whitespace when loadError is undefined", async () => {
        const tab = createMockTab({ id: "t1", filePath: "/workspace/t1.ts", dirty: true, isScratch: false, loadError: undefined });
        const { host } = createMockHost();

        vi.mocked(snapshot).mockReturnValue({ tabs: [tab] } as any);
        vi.mocked(RpcApi.WriteEditorFileCommand).mockRejectedValue(new Error("Disk full"));

        const show = vi.fn();
        const res = await saveUnsavedTabs(host, show);

        expect(show).toHaveBeenCalledWith(tab.id);
        // "t1.ts wasn't saved. " with loadError="" -> .trim() trims the trailing space
        expect(res).toBe("t1.ts wasn't saved.");
    });
});

describe("saveScratchAs", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(RpcApi.WriteEditorFileCommand).mockResolvedValue({} as any);
        vi.mocked(RpcApi.MoveScratchFileCommand).mockResolvedValue({ file_path: "/workspace/new-file.ts" } as any);
    });

    it("returns notUntitled when tabId is given but tab is not a scratch tab", async () => {
        const otherTab = createMockTab({ id: "t-other", isScratch: true, scratchId: "sc-other" });
        const normalTab = createMockTab({ id: "t-normal", isScratch: false });
        const { host } = createMockHost(normalTab);
        vi.mocked(snapshot).mockReturnValue({ tabs: [otherTab, normalTab] } as any);

        const res = await saveScratchAs(host, "/workspace/dest.ts", true, "t-normal");
        expect(res).toBe("That tab is no longer an Untitled document");
        expect(RpcApi.MoveScratchFileCommand).not.toHaveBeenCalled();
    });

    it("returns notUntitled when tab is scratch but lacks scratchId", async () => {
        const noScratchIdTab = createMockTab({ id: "t-bad-scratch", isScratch: true, scratchId: undefined });
        const { host } = createMockHost(noScratchIdTab);
        vi.mocked(snapshot).mockReturnValue({ tabs: [noScratchIdTab] } as any);

        const res = await saveScratchAs(host, "/workspace/dest.ts", true, "t-bad-scratch");
        expect(res).toBe("That tab is no longer an Untitled document");
    });

    it("returns null when no tab is scratch and tabId is omitted", async () => {
        const normalTab = createMockTab({ isScratch: false });
        const { host } = createMockHost(normalTab);

        const res = await saveScratchAs(host, "/workspace/dest.ts", true);
        expect(res).toBeNull();
    });

    it("flushes in-memory buffer to scratch file, moves scratch file, promotes, and shows saved file", async () => {
        const otherReadOnlyTab = createMockTab({ id: "t-other", readOnly: true });
        const scratchTab = createMockTab({
            id: "t-scratch",
            filePath: "/tmp/scratch.txt",
            isScratch: true,
            scratchId: "sc-123",
            readOnly: false,
        });
        const { host } = createMockHost(scratchTab, "live scratch edits");
        vi.mocked(snapshot).mockReturnValue({ tabs: [otherReadOnlyTab, scratchTab] } as any);

        const res = await saveScratchAs(host, "/workspace/promoted.ts", true, "t-scratch");

        expect(res).toBeNull();
        // In-memory buffer is flushed before scratch file is moved
        expect(
            vi.mocked(RpcApi.WriteEditorFileCommand).mock.invocationCallOrder[0]
        ).toBeLessThan(
            vi.mocked(RpcApi.MoveScratchFileCommand).mock.invocationCallOrder[0]
        );
        // Flushes in-memory buffer first
        expect(RpcApi.WriteEditorFileCommand).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({
                path: "/tmp/scratch.txt",
                content: "live scratch edits",
            })
        );
        // Moves scratch file to destination
        expect(RpcApi.MoveScratchFileCommand).toHaveBeenCalledWith(expect.anything(), {
            scratch_id: "sc-123",
            destination_path: "/workspace/promoted.ts",
        });
        // Dispatches PromoteScratch and TabContentLoaded with readOnly: false
        expect(dispatch).toHaveBeenCalledWith("block-edit-1", {
            type: "PromoteScratch",
            tabId: "t-scratch",
            newPath: "/workspace/new-file.ts",
            source: "user",
        });
        expect(dispatch).toHaveBeenCalledWith(
            "block-edit-1",
            expect.objectContaining({
                type: "TabContentLoaded",
                tabId: "t-scratch",
                readOnly: false,
            })
        );
        expect(host.showSaved).toHaveBeenCalledWith("t-scratch", "/workspace/new-file.ts");
    });

    it("when scratch flush fails, nothing is moved and nothing is promoted", async () => {
        const scratchTab = createMockTab({
            id: "t-scratch",
            filePath: "/tmp/scratch.txt",
            isScratch: true,
            scratchId: "sc-123",
        });
        const { host } = createMockHost(scratchTab);
        vi.mocked(RpcApi.WriteEditorFileCommand).mockRejectedValueOnce(new Error("Disk full"));

        const res = await saveScratchAs(host, "/workspace/promoted.ts", true);

        expect(res).toContain("Disk full");
        expect(RpcApi.MoveScratchFileCommand).not.toHaveBeenCalled();
        expect(dispatch).not.toHaveBeenCalledWith(
            "block-edit-1",
            expect.objectContaining({ type: "PromoteScratch" })
        );
    });

    it("marks tab dirty if text was typed while saveScratchAs move was in flight", async () => {
        const scratchTab = createMockTab({
            id: "t-scratch",
            filePath: "/tmp/scratch.txt",
            isScratch: true,
            scratchId: "sc-123",
        });
        const { host, setText } = createMockHost(scratchTab, "initial buffer");

        vi.mocked(RpcApi.MoveScratchFileCommand).mockImplementationOnce(async () => {
            // User types more text while MoveScratchFileCommand is executing
            setText("more text typed during move");
            return { file_path: "/workspace/new-file.ts" } as any;
        });

        const res = await saveScratchAs(host, "/workspace/promoted.ts", true);

        expect(res).toBeNull();
        expect(dispatch).toHaveBeenCalledWith("block-edit-1", {
            type: "MarkDirty",
            tabId: "t-scratch",
            source: "system",
        });
    });

    it("reports failure via fail and returns message when scratch move fails", async () => {
        const scratchTab = createMockTab({
            id: "t-scratch",
            filePath: "/tmp/scratch.txt",
            isScratch: true,
            scratchId: "sc-123",
        });
        const { host } = createMockHost(scratchTab);
        vi.mocked(RpcApi.MoveScratchFileCommand).mockRejectedValueOnce(new Error("File already exists"));

        const res = await saveScratchAs(host, "/workspace/existing.ts", true);

        expect(res).toContain("File already exists");
        expect(dispatch).toHaveBeenCalledWith("block-edit-1", {
            type: "TabContentLoadFailed",
            tabId: "t-scratch",
            error: expect.any(String),
            source: "system",
        });
    });
});
