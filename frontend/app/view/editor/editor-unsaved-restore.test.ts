// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Unit tests for restoring unsaved editor text and watching restored tabs. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
    dispatch,
    registerEditorPane,
    resetAllSlots,
    snapshot,
    unregisterEditorPane,
} from "@/app/store/editor-pane-state-store";
import type { EditorViewModel } from "./editor-model";
import {
    checkRestored,
    restoreUnsavedText,
    unsavedTextKeeper,
} from "./editor-unsaved-restore";
import {
    resetUnsavedTextForTests,
    UnsavedTextKeeper,
    unsavedTextOf,
    type UnsavedText,
} from "./editor-unsaved-text";
import type { TabEncoding } from "./editor-encoding";

const mockEncoding: TabEncoding = {
    encoding: "UTF-8",
    bom: "none",
    lineEnding: "lf",
    hadDecodeErrors: false,
};

function makeMockModel(blockId = "block-test-1"): EditorViewModel {
    let version = 0;
    return {
        blockId,
        _contentByTab: new Map<string, string>(),
        _encodingByTab: new Map<string, TabEncoding>(),
        _contentVersion: [() => version, (fn: (v: number) => number) => { version = fn(version); }],
        gate: {
            wouldAsk: vi.fn().mockResolvedValue(false),
        },
        _syncWatch: vi.fn(),
        diskConflicts: {
            noteChange: vi.fn().mockResolvedValue(undefined),
        },
    } as unknown as EditorViewModel;
}

describe("unsavedTextKeeper", () => {
    beforeEach(() => {
        resetAllSlots();
        resetUnsavedTextForTests();
    });

    afterEach(() => {
        resetAllSlots();
        resetUnsavedTextForTests();
    });

    it("returns an UnsavedTextKeeper instance for the model's blockId", () => {
        const model = makeMockModel("b-inst");
        const keeper = unsavedTextKeeper(model);
        expect(keeper).toBeInstanceOf(UnsavedTextKeeper);
    });

    it("yields empty list when snapshot has no tabs or block is unregistered", () => {
        const model = makeMockModel("b-empty");
        const keeper = unsavedTextKeeper(model);
        expect(keeper.flush()).toBe(true);
        expect(unsavedTextOf("b-empty")).toEqual([]);
    });

    it("skips tabs that are not dirty even if content exists in model", () => {
        const blockId = "b-clean";
        const model = makeMockModel(blockId);
        registerEditorPane(blockId);
        dispatch(blockId, { type: "OpenFile", path: "/clean.ts" });
        const tab = snapshot(blockId)!.tabs[0];
        model._contentByTab.set(tab.id, "clean content");

        const keeper = unsavedTextKeeper(model);
        keeper.flush();
        expect(unsavedTextOf(blockId)).toEqual([]);
    });

    it("skips dirty tabs whose content is undefined in model", () => {
        const blockId = "b-undefined";
        const model = makeMockModel(blockId);
        registerEditorPane(blockId);
        dispatch(blockId, { type: "OpenFile", path: "/dirty-no-content.ts" });
        const tab = snapshot(blockId)!.tabs[0];
        dispatch(blockId, { type: "MarkDirty", tabId: tab.id });

        const keeper = unsavedTextKeeper(model);
        keeper.flush();
        expect(unsavedTextOf(blockId)).toEqual([]);
    });

    it("keeps dirty tabs with content, hash, and optional encoding", () => {
        const blockId = "b-dirty";
        const model = makeMockModel(blockId);
        registerEditorPane(blockId);
        dispatch(blockId, { type: "OpenFile", path: "/file.ts" });
        const tab = snapshot(blockId)!.tabs[0];
        dispatch(blockId, { type: "TabContentLoaded", tabId: tab.id, contentHash: "hash-123" });
        dispatch(blockId, { type: "MarkDirty", tabId: tab.id });
        model._contentByTab.set(tab.id, "unsaved code");
        model._encodingByTab.set(tab.id, mockEncoding);

        const keeper = unsavedTextKeeper(model);
        keeper.flush();
        expect(unsavedTextOf(blockId)).toEqual([
            {
                path: "/file.ts",
                text: "unsaved code",
                hash: "hash-123",
                encoding: mockEncoding,
            },
        ]);
    });

    it("leaves encoding undefined if not set in _encodingByTab", () => {
        const blockId = "b-no-enc";
        const model = makeMockModel(blockId);
        registerEditorPane(blockId);
        dispatch(blockId, { type: "OpenFile", path: "/no-enc.ts" });
        const tab = snapshot(blockId)!.tabs[0];
        dispatch(blockId, { type: "TabContentLoaded", tabId: tab.id, contentHash: "h-plain" });
        dispatch(blockId, { type: "MarkDirty", tabId: tab.id });
        model._contentByTab.set(tab.id, "code without encoding");

        const keeper = unsavedTextKeeper(model);
        keeper.flush();
        expect(unsavedTextOf(blockId)).toEqual([
            {
                path: "/no-enc.ts",
                text: "code without encoding",
                hash: "h-plain",
                encoding: undefined,
            },
        ]);
    });

    it("filters mixed tabs correctly, only including dirty tabs with text", () => {
        const blockId = "b-mixed";
        const model = makeMockModel(blockId);
        registerEditorPane(blockId);

        // Tab 1: clean with text
        dispatch(blockId, { type: "OpenFile", path: "/t1.ts" });
        const t1 = snapshot(blockId)!.tabs.find((t) => t.filePath === "/t1.ts")!;
        model._contentByTab.set(t1.id, "clean text");

        // Tab 2: dirty with text
        dispatch(blockId, { type: "OpenFile", path: "/t2.ts" });
        const t2 = snapshot(blockId)!.tabs.find((t) => t.filePath === "/t2.ts")!;
        dispatch(blockId, { type: "TabContentLoaded", tabId: t2.id, contentHash: "h2" });
        dispatch(blockId, { type: "MarkDirty", tabId: t2.id });
        model._contentByTab.set(t2.id, "dirty text 2");

        // Tab 3: dirty without text
        dispatch(blockId, { type: "OpenFile", path: "/t3.ts" });
        const t3 = snapshot(blockId)!.tabs.find((t) => t.filePath === "/t3.ts")!;
        dispatch(blockId, { type: "MarkDirty", tabId: t3.id });

        const keeper = unsavedTextKeeper(model);
        keeper.flush();
        expect(unsavedTextOf(blockId)).toEqual([
            {
                path: "/t2.ts",
                text: "dirty text 2",
                hash: "h2",
                encoding: undefined,
            },
        ]);
    });
});

describe("restoreUnsavedText", () => {
    beforeEach(() => {
        resetAllSlots();
        resetUnsavedTextForTests();
    });

    afterEach(() => {
        resetAllSlots();
        resetUnsavedTextForTests();
    });

    it("opens missing tabs, sets content/encoding, marks dirty, and bumps contentVersion", () => {
        const blockId = "b-restore-1";
        const model = makeMockModel(blockId);
        registerEditorPane(blockId);

        const left: UnsavedText[] = [
            { path: "/repo/file1.ts", text: "let a = 1;", hash: "hash-a", encoding: mockEncoding },
        ];

        const restored = restoreUnsavedText(model, left);
        const tab = snapshot(blockId)!.tabs.find((t) => t.filePath === "/repo/file1.ts");

        expect(tab).toBeDefined();
        expect(tab!.dirty).toBe(true);
        expect(tab!.contentHash).toBe("hash-a");
        expect(model._contentByTab.get(tab!.id)).toBe("let a = 1;");
        expect(model._encodingByTab.get(tab!.id)).toEqual(mockEncoding);
        expect(restored).toEqual(new Set([tab!.id]));
        expect(model._contentVersion[0]()).toBe(1);
    });

    it("does not set encoding in _encodingByTab when encoding is omitted", () => {
        const blockId = "b-restore-no-enc";
        const model = makeMockModel(blockId);
        registerEditorPane(blockId);

        const left: UnsavedText[] = [
            { path: "/repo/plain.ts", text: "plain content", hash: "h-plain" },
        ];

        const restored = restoreUnsavedText(model, left);
        const tab = snapshot(blockId)!.tabs.find((t) => t.filePath === "/repo/plain.ts");

        expect(tab).toBeDefined();
        expect(model._contentByTab.get(tab!.id)).toBe("plain content");
        expect(model._encodingByTab.has(tab!.id)).toBe(false);
        expect(restored).toEqual(new Set([tab!.id]));
    });

    it("updates existing open tab without re-opening it", () => {
        const blockId = "b-restore-existing";
        const model = makeMockModel(blockId);
        registerEditorPane(blockId);
        dispatch(blockId, { type: "OpenFile", path: "/repo/open.ts" });

        const initialTab = snapshot(blockId)!.tabs.find((t) => t.filePath === "/repo/open.ts")!;
        const initialTabCount = snapshot(blockId)!.tabs.length;

        const left: UnsavedText[] = [
            { path: "/repo/open.ts", text: "edited while away", hash: "new-hash", encoding: mockEncoding },
        ];

        const restored = restoreUnsavedText(model, left);
        expect(snapshot(blockId)!.tabs.length).toBe(initialTabCount);
        expect(model._contentByTab.get(initialTab.id)).toBe("edited while away");
        expect(restored).toEqual(new Set([initialTab.id]));
        expect(model._contentVersion[0]()).toBe(1);
    });

    it("returns empty set and does not bump version when left is empty", () => {
        const blockId = "b-restore-empty";
        const model = makeMockModel(blockId);
        registerEditorPane(blockId);

        const restored = restoreUnsavedText(model, []);
        expect(restored.size).toBe(0);
        expect(model._contentVersion[0]()).toBe(0);
    });

    it("restores multiple files and bumps version once", () => {
        const blockId = "b-restore-multi";
        const model = makeMockModel(blockId);
        registerEditorPane(blockId);

        const left: UnsavedText[] = [
            { path: "/file-a.ts", text: "content a", hash: "ha" },
            { path: "/file-b.ts", text: "content b", hash: "hb" },
        ];

        const restored = restoreUnsavedText(model, left);
        expect(restored.size).toBe(2);
        expect(model._contentVersion[0]()).toBe(1);
    });

    it("throws if pane was not registered before restoring unsaved text", () => {
        const blockId = "b-unregistered";
        const model = makeMockModel(blockId);
        const left: UnsavedText[] = [
            { path: "/missing.ts", text: "text", hash: "hm" },
        ];

        expect(() => restoreUnsavedText(model, left)).toThrow(/unregistered pane/);
        expect(model._contentVersion[0]()).toBe(0);
    });
});

describe("checkRestored", () => {
    it("returns immediately without syncWatch or diskConflicts when gate.wouldAsk is true", async () => {
        const model = makeMockModel("b-check-ask");
        (model.gate.wouldAsk as unknown as ReturnType<typeof vi.fn>).mockResolvedValue(true);

        const tab = { id: "tab-1", filePath: "/path/conflict.ts", contentHash: "hash-1" };
        await checkRestored(model, tab);

        expect(model.gate.wouldAsk).toHaveBeenCalledWith("/path/conflict.ts");
        expect(model._syncWatch).not.toHaveBeenCalled();
        expect(model.diskConflicts.noteChange).not.toHaveBeenCalled();
    });

    it("calls _syncWatch and diskConflicts.noteChange when gate.wouldAsk is false", async () => {
        const model = makeMockModel("b-check-ok");
        (model.gate.wouldAsk as unknown as ReturnType<typeof vi.fn>).mockResolvedValue(false);

        const tab = { id: "tab-2", filePath: "/path/normal.ts", contentHash: "hash-2" };
        await checkRestored(model, tab);

        expect(model.gate.wouldAsk).toHaveBeenCalledWith("/path/normal.ts");
        expect(model._syncWatch).toHaveBeenCalledWith("tab-2", "/path/normal.ts");
        expect(model.diskConflicts.noteChange).toHaveBeenCalledWith(tab);
    });
});
