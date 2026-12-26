// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// "Save and continue" saves every unsaved file, and says why one is still unsaved.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    files: new Map<string, string>(),
    writes: [] as string[],
    refused: null as string | null,
    deleted: new Set<string>(),
}));

vi.mock("@/app/store/global", async (orig) => ({
    ...(await orig<typeof import("@/app/store/global")>()),
    pushNotification: () => {},
}));
vi.mock("@/app/store/rpc-api", () => {
    const specific: Record<string, (c: unknown, req: any) => Promise<unknown>> = {
        FileProbeCommand: async () => ({ size: 0, mtime: 0, kind: "text", mime: "text/plain", text: { encoding: "utf-8", bom: "none" } }),
        ReadEditorFileCommand: async (_c, req) => {
            if (h.deleted.has(req.path)) throw new Error("not found");
            return { content: h.files.get(req.path) ?? "" };
        },
        WriteEditorFileCommand: async (_c, req) => {
            if (req.path === h.refused) throw new Error("permission denied");
            h.writes.push(req.path);
            h.files.set(req.path, req.content);
            return {};
        },
        CreateScratchFileCommand: async () => ({ file_path: "/tmp/scratch-1.md", scratch_id: "scratch-1", display_name: "Untitled-1" }),
    };
    return { RpcApi: new Proxy(specific, { get: (t, k: string) => (k in t ? t[k] : async () => ({})) }) };
});
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/services", () => ({ WorkspaceService: {} }));
vi.mock("@/app/store/mps", () => ({ muxEventSubscribe: () => () => {}, onMuxEvent: () => () => {} }));
vi.mock("@/app/drag/file-drop", () => ({ registerFileDropTarget: () => () => {} }));
vi.mock("@/app/drag/file-drop-actions", () => ({ notifyDrop: { cantOpen: () => {}, cantMove: () => {} } }));

import { createSignal } from "solid-js";
import { snapshot } from "@/app/store/editor-pane-state-store";
import { EditorViewModel } from "./editor-model";

let blocks = 0;
const models: EditorViewModel[] = [];
function modelOf(): EditorViewModel {
    const [meta, setMeta] = createSignal<Record<string, unknown>>({});
    const model = new EditorViewModel({
        blockId: `save-all${++blocks}`,
        meta: () => meta() as MetaType,
        setMeta: async (patch) => void setMeta({ ...meta(), ...patch }),
        isFocused: () => true,
        visibility: () => "active",
    });
    models.push(model);
    return model;
}
const tabs = (model: EditorViewModel) => snapshot(model.blockId)!.tabs;
const dirty = (model: EditorViewModel) => tabs(model).filter((t) => t.dirty).map((t) => t.filePath);
const inFront = (model: EditorViewModel) => tabs(model).find((t) => t.id === snapshot(model.blockId)!.activeTabId)!.filePath;

/** Opens each file and types into it. */
async function typed(model: EditorViewModel, ...paths: string[]) {
    for (const path of paths) {
        await model.openFile(path);
        model.onContentChange(`typed in ${path}`);
    }
}

beforeEach(() => {
    h.files.clear();
    h.files.set("/home/u/a.txt", "one");
    h.files.set("/home/u/b.txt", "two");
    h.writes.length = 0;
    h.refused = null;
    h.deleted.clear();
});
afterEach(() => {
    for (const model of models.splice(0)) model.dispose();
});

describe("saveUnsaved", () => {
    it("saves every unsaved file, not only the one in front", async () => {
        const model = modelOf();
        await typed(model, "/home/u/a.txt", "/home/u/b.txt");
        await expect(model.saveUnsaved()).resolves.toBeNull();
        expect(h.files.get("/home/u/a.txt")).toBe("typed in /home/u/a.txt");
        expect(h.files.get("/home/u/b.txt")).toBe("typed in /home/u/b.txt");
        expect(dirty(model)).toEqual([]);
    });

    it("says why a file is still unsaved, and shows that file", async () => {
        const model = modelOf();
        await typed(model, "/home/u/a.txt", "/home/u/b.txt");
        h.refused = "/home/u/a.txt";
        const why = await model.saveUnsaved();
        expect(why).toContain("a.txt");
        expect(why).toContain("permission denied");
        expect(dirty(model)).toEqual(["/home/u/a.txt"]);
        expect(inFront(model)).toBe("/home/u/a.txt");
        expect(h.writes).toEqual(["/home/u/b.txt"]);
    });

    it("leaves an untitled tab unsaved: it has no file name yet", async () => {
        const model = modelOf();
        await typed(model, "/home/u/a.txt");
        await model.openScratch(false);
        model.onContentChange("kept nowhere yet");
        await model.openFile("/home/u/a.txt");
        const why = await model.saveUnsaved();
        expect(why).toContain("Untitled-1");
        expect(h.writes).toEqual(["/home/u/a.txt"]);
        expect(dirty(model)).toEqual(["/tmp/scratch-1.md"]);
        expect(inFront(model)).toBe("/tmp/scratch-1.md");
    });

    it("writes back a file that was deleted on disk, though it is not the one in front", async () => {
        const model = modelOf();
        await model.openFile("/home/u/a.txt");
        await typed(model, "/home/u/b.txt");
        h.files.delete("/home/u/a.txt");
        h.deleted.add("/home/u/a.txt");
        // What the file watcher brings when the file is removed.
        await (model as any)._handleExternalFileChanged("/home/u/a.txt", true);
        expect(dirty(model)).toEqual(["/home/u/a.txt", "/home/u/b.txt"]);
        await expect(model.saveUnsaved()).resolves.toBeNull();
        expect(h.files.get("/home/u/a.txt")).toBe("one");
        expect(dirty(model)).toEqual([]);
    });

    it("does not write over a file that changed on disk", async () => {
        const model = modelOf();
        await typed(model, "/home/u/a.txt");
        h.files.set("/home/u/a.txt", "the agent's text");
        const why = await model.saveUnsaved();
        expect(why).toContain("a.txt");
        expect(why).toContain("disk");
        expect(h.writes).toEqual([]);
        expect(dirty(model)).toEqual(["/home/u/a.txt"]);
    });
});
