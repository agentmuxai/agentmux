// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Each window says on its own window record how many Editor files it holds unsaved. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    writes: [] as [string, unknown][],
    panes: [] as unknown[],
    failNext: false,
    gone: new Set<string>(),
}));

vi.mock("@/app/store/services", () => ({
    ObjectService: {
        UpdateObjectMeta: async (oref: string, meta: Record<string, unknown>) => {
            if (h.failNext) {
                h.failNext = false;
                throw new Error("srv is not answering");
            }
            h.writes.push([oref, meta["window:unsavedfiles"]]);
            h.panes.push(meta["window:unsavedpanes"]);
        },
    },
}));
vi.mock("@/app/store/mos", () => ({
    makeORef: (t: string, id: string) => `${t}:${id}`,
    reloadMuxObject: async (oref: string) => {
        if (h.gone.has(oref)) throw new Error(`not found: ${oref}`);
        return {};
    },
}));

import { dispatch, registerEditorPane, resetAllSlots, snapshot, unregisterEditorPane } from "@/app/store/editor-pane-state-store";
import { registerPaneSlot, UnsavedQuestion } from "./editor-unsaved";
import { publishUnsavedFiles } from "./editor-unsaved-publish";

const settle = () => new Promise((r) => setTimeout(r, 0));
const counts = () => h.writes.map(([, count]) => count);

/** An Editor pane with one file open; returns the file's tab id. */
function openFile(blockId: string, path: string): string {
    registerEditorPane(blockId);
    dispatch(blockId, { type: "OpenFile", path });
    return snapshot(blockId)!.activeTabId!;
}

describe("publishUnsavedFiles", () => {
    let stop: (() => void) | undefined;

    beforeEach(() => {
        h.writes = [];
        h.panes = [];
        h.failNext = false;
        h.gone.clear();
        sessionStorage.clear();
        resetAllSlots();
    });
    afterEach(() => {
        stop?.();
        vi.useRealTimers();
    });

    it("says none at the start, on the window's own record", async () => {
        stop = publishUnsavedFiles("win-1");
        await settle();
        expect(h.writes).toEqual([["window:win-1", 0]]);
    });

    it("follows the count of files with unsaved text, and writes only when it changes", async () => {
        stop = publishUnsavedFiles("win-1");
        await settle();
        const a = openFile("ed-1", "/tmp/a.txt");
        const b = openFile("ed-2", "/tmp/b.txt");
        dispatch("ed-1", { type: "MarkDirty", tabId: a });
        await settle();
        dispatch("ed-2", { type: "MarkDirty", tabId: b });
        await settle();
        dispatch("ed-1", { type: "ClearDirty", tabId: a });
        await settle();
        expect(counts()).toEqual([0, 1, 2, 1]);
        // The pane goes, and its unsaved text with it.
        unregisterEditorPane("ed-2");
        await settle();
        expect(counts()).toEqual([0, 1, 2, 1, 0]);
    });

    it("says which panes hold unsaved text, also when the count stays the same", async () => {
        stop = publishUnsavedFiles("win-1");
        await settle();
        const forget = [registerPaneSlot("ed-b", new UnsavedQuestion()), registerPaneSlot("ed-a", new UnsavedQuestion())];
        const b = openFile("ed-b", "/tmp/b.txt");
        const a = openFile("ed-a", "/tmp/a.txt");
        dispatch("ed-b", { type: "MarkDirty", tabId: b });
        await settle();
        // One is saved as the other is typed into: the same count, another pane.
        dispatch("ed-b", { type: "ClearDirty", tabId: b });
        dispatch("ed-a", { type: "MarkDirty", tabId: a });
        await settle();
        expect(counts()).toEqual([0, 1, 1]);
        expect(h.panes).toEqual([[], ["ed-b"], ["ed-a"]]);
        for (const unregister of forget) unregister();
    });

    it("tries again when the write fails, rather than leave an old count", async () => {
        vi.useFakeTimers();
        stop = publishUnsavedFiles("win-1");
        await vi.advanceTimersByTimeAsync(0);
        const a = openFile("ed-1", "/tmp/a.txt");
        h.failNext = true;
        dispatch("ed-1", { type: "MarkDirty", tabId: a });
        await vi.advanceTimersByTimeAsync(5000);
        expect(counts()).toEqual([0, 1]);
    });

    it("forgets text kept for a pane that was closed before it was shown again, and stops counting it", async () => {
        vi.useFakeTimers();
        sessionStorage.setItem("agentmux:editor-unsaved:ed-1:/tmp/a.txt", JSON.stringify({ path: "/tmp/a.txt", text: "x", hash: "" }));
        stop = publishUnsavedFiles("win-1");
        await vi.advanceTimersByTimeAsync(0);
        expect(counts()).toEqual([1]);
        // Closed by an agent or from another window: no Editor here says so.
        h.gone.add("block:ed-1");
        await vi.advanceTimersByTimeAsync(11_000);
        expect(counts()).toEqual([1, 0]);
        expect(sessionStorage.length).toBe(0);
    });

    it("counts text a reload kept in a pane not shown since, then what its Editor holds once it is there", async () => {
        const keep = (path: string) => sessionStorage.setItem(`agentmux:editor-unsaved:ed-1:${path}`, JSON.stringify({ path, text: "x", hash: "" }));
        keep("/tmp/a.txt");
        keep("C:\\b.txt");
        stop = publishUnsavedFiles("win-1");
        await settle();
        expect(counts()).toEqual([2]);
        // Shown: the Editor holds both files again, and the kept copies are not counted a second time.
        const a = openFile("ed-1", "/tmp/a.txt");
        dispatch("ed-1", { type: "MarkDirty", tabId: a });
        const b = openFile("ed-1", "C:\\b.txt");
        dispatch("ed-1", { type: "MarkDirty", tabId: b });
        await settle();
        expect(counts()).toEqual([2]);
        dispatch("ed-1", { type: "ClearDirty", tabId: a });
        await settle();
        expect(counts()).toEqual([2, 1]);
    });
});
