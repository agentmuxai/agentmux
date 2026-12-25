// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Text a person has typed or a file already holds is never dropped by a read or a save that took a while.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    files: new Map<string, string>(),
    reads: 0,
    writes: [] as { path: string; content: string }[],
    readGate: null as Promise<void> | null,
    writeGate: null as Promise<void> | null,
    notifyReadStarted: null as (() => void) | null,
    notifyWriteStarted: null as (() => void) | null,
}));

vi.mock("@/app/store/global", async (orig) => ({
    ...(await orig<typeof import("@/app/store/global")>()),
    pushNotification: () => {},
}));
vi.mock("@/app/store/rpc-api", () => {
    const specific: Record<string, (c: unknown, req: any) => Promise<unknown>> = {
        FileProbeCommand: async () => ({ size: 0, mtime: 0, kind: "text", mime: "text/plain", text: { encoding: "utf-8", bom: "none" } }),
        ReadEditorFileCommand: async (_c, req) => {
            h.reads++;
            // What srv read, taken before a test lets the answer come back.
            const content = h.files.get(req.path);
            h.notifyReadStarted?.();
            h.notifyReadStarted = null;
            await h.readGate;
            if (content === undefined) throw new Error("No such file");
            return { content };
        },
        WriteEditorFileCommand: async (_c, req) => {
            h.writes.push({ path: req.path, content: req.content });
            h.notifyWriteStarted?.();
            h.notifyWriteStarted = null;
            await h.writeGate;
            h.files.set(req.path, req.content);
            return {};
        },
        MoveScratchFileCommand: async (_c, req) => {
            h.files.set(req.destination_path, h.files.get("/tmp/scratch-1.md") ?? "");
            return { file_path: req.destination_path };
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
        blockId: `loss${++blocks}`,
        meta: () => meta() as MetaType,
        setMeta: async (patch) => void setMeta({ ...meta(), ...patch }),
        isFocused: () => true,
        visibility: () => "active",
    });
    models.push(model);
    return model;
}
const flush = async () => {
    for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
/** Holds the next reads or writes until the returned function is called. */
function hold(gate: "readGate" | "writeGate"): () => Promise<void> {
    let release!: () => void;
    h[gate] = new Promise<void>((resolve) => (release = resolve));
    return async () => {
        h[gate] = null;
        release();
        await flush();
    };
}
/** Resolves when the next read or write has reached the mock and is waiting on its gate. */
function started(kind: "read" | "write"): Promise<void> {
    return new Promise((resolve) => {
        if (kind === "read") h.notifyReadStarted = resolve;
        else h.notifyWriteStarted = resolve;
    });
}
const tabOf = (model: EditorViewModel) => snapshot(model.blockId)!.tabs.find((t) => t.id === model.activeIdAtom())!;
const textOf = (model: EditorViewModel) => model.contentAtom();
const buffer = (model: EditorViewModel): string => (model as any)._contentByTab.get(model.activeIdAtom()!);
const changedOnDisk = (model: EditorViewModel, path: string): Promise<void> => (model as any)._handleExternalFileChanged(path);

beforeEach(() => {
    h.files.clear();
    h.files.set("/home/u/a.txt", "one");
    h.reads = 0;
    h.writes.length = 0;
    h.readGate = null;
    h.writeGate = null;
    h.notifyReadStarted = null;
    h.notifyWriteStarted = null;
});
afterEach(async () => {
    h.readGate = null;
    h.writeGate = null;
    h.notifyReadStarted = null;
    h.notifyWriteStarted = null;
    for (const model of models.splice(0)) model.dispose();
    await flush();
});

describe("a reload that was in flight while the person typed", () => {
    it("keeps the typed text and asks Reload or Keep mine", async () => {
        const model = modelOf();
        await model.openFile("/home/u/a.txt");
        h.files.set("/home/u/a.txt", "the agent's text");
        const reading = started("read");
        const release = hold("readGate");
        const reloading = changedOnDisk(model, "/home/u/a.txt");
        await reading;
        model.onContentChange("one and typed");
        await release();
        await reloading;
        await flush();
        expect(buffer(model)).toBe("one and typed");
        expect(textOf(model)).not.toBe("the agent's text");
        expect(tabOf(model).dirty).toBe(true);
        expect(model.diskConflicts.has(tabOf(model).id)).toBe(true);
        // The tab still says what it was loaded from, so a save asks too.
        await model.saveFile();
        expect(h.writes).toEqual([]);
    });
});

describe("a save that was in flight while the person typed", () => {
    it("leaves the tab unsaved, holding the newer text", async () => {
        const model = modelOf();
        await model.openFile("/home/u/a.txt");
        model.onContentChange("saved text");
        const writing = started("write");
        const release = hold("writeGate");
        const saving = model.saveFile();
        await writing;
        model.onContentChange("saved text and newer");
        await release();
        await saving;
        expect(h.files.get("/home/u/a.txt")).toBe("saved text");
        expect(tabOf(model).dirty).toBe(true);
        expect(buffer(model)).toBe("saved text and newer");
        // The disk holds what was written: the next save goes ahead with no question.
        await model.saveFile();
        expect(h.files.get("/home/u/a.txt")).toBe("saved text and newer");
        expect(tabOf(model).dirty).toBe(false);
    });

    it("keeps the newer text of an untitled tab through Save As", async () => {
        const model = modelOf();
        h.files.set("/tmp/scratch-1.md", "");
        await model.openScratch(false);
        model.onContentChange("saved text");
        const writing = started("write");
        const release = hold("writeGate");
        const saving = model.saveFileAs("/home/u/kept.txt");
        await writing;
        model.onContentChange("saved text and newer");
        await release();
        expect(await saving).toBeNull();
        await flush();
        expect(tabOf(model).filePath).toContain("kept.txt");
        expect(buffer(model)).toBe("saved text and newer");
        expect(tabOf(model).dirty).toBe(true);
    });
});

describe("a save of a tab whose file was not read", () => {
    it("writes nothing while the read is still running", async () => {
        const model = modelOf();
        const reading = started("read");
        const release = hold("readGate");
        const opening = model.openFile("/home/u/a.txt");
        await reading;
        await model.saveFile();
        expect(h.writes).toEqual([]);
        await release();
        await opening;
    });

    it("writes nothing after the read failed", async () => {
        const model = modelOf();
        await model.openFile("/home/u/gone.txt");
        await model.saveFile();
        expect(h.writes).toEqual([]);
    });
});
