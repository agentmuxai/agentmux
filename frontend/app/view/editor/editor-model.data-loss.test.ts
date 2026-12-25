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
    writeError: null as string | null,
    /** What runs when the app has reconnected, and the files asked to be watched. */
    reconnect: [] as (() => void)[],
    watched: [] as string[],
    notifyReadStarted: null as (() => void) | null,
    notifyWriteStarted: null as (() => void) | null,
}));
vi.mock("@/app/store/domain-store", async (orig) => ({
    ...(await orig<typeof import("@/app/store/domain-store")>()),
    onReconnectRefresh: (fn: () => void) => {
        h.reconnect.push(fn);
        return () => void h.reconnect.splice(h.reconnect.indexOf(fn), 1);
    },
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
            if (content === undefined) throw new Error("readeditorfile: No such file or directory (os error 2)");
            return { content };
        },
        WriteEditorFileCommand: async (_c, req) => {
            h.writes.push({ path: req.path, content: req.content });
            h.notifyWriteStarted?.();
            h.notifyWriteStarted = null;
            await h.writeGate;
            if (h.writeError) throw new Error(h.writeError);
            h.files.set(req.path, req.content);
            return {};
        },
        MoveScratchFileCommand: async (_c, req) => {
            h.files.set(req.destination_path, h.files.get("/tmp/scratch-1.md") ?? "");
            return { file_path: req.destination_path };
        },
        WatchEditorFileCommand: async (_c, req) => void h.watched.push(req.path),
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
const changedOnDisk = (model: EditorViewModel, path: string, removed?: boolean): Promise<void> => (model as any)._handleExternalFileChanged(path, removed);

beforeEach(() => {
    h.files.clear();
    h.files.set("/home/u/a.txt", "one");
    h.reads = 0;
    h.writes.length = 0;
    h.readGate = null;
    h.writeGate = null;
    h.writeError = null;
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

describe("an open file deleted on disk", () => {
    it("is marked so, keeps its text, and saving writes it again", async () => {
        const model = modelOf();
        await model.openFile("/home/u/a.txt");
        const { id } = tabOf(model);
        h.files.delete("/home/u/a.txt");
        await changedOnDisk(model, "/home/u/a.txt", true);
        expect(model.diskConflicts.isGone(id)).toBe(true);
        expect(buffer(model)).toBe("one");
        await model.saveFile();
        expect(h.writes).toEqual([{ path: "/home/u/a.txt", content: "one" }]);
        expect(model.diskConflicts.isGone(id)).toBe(false);
    });

    it("is no longer marked when the file is back, and a save over other text still asks", async () => {
        const model = modelOf();
        await model.openFile("/home/u/a.txt");
        const { id } = tabOf(model);
        model.onContentChange("one and typed");
        h.files.delete("/home/u/a.txt");
        await changedOnDisk(model, "/home/u/a.txt", true);
        // Back with other text before the watcher says so: a save still reads it first.
        h.files.set("/home/u/a.txt", "someone else's");
        await model.saveFile();
        expect(h.writes).toEqual([]);
        await changedOnDisk(model, "/home/u/a.txt");
        await flush();
        expect(model.diskConflicts.isGone(id)).toBe(false);
        expect(model.diskConflicts.has(id)).toBe(true);
        expect(buffer(model)).toBe("one and typed");
    });
});

describe("open files after the app reconnects", () => {
    const reconnect = async () => {
        for (const fn of h.reconnect) fn();
        await flush();
    };

    it("are watched again, and read: a clean tab reloads, an edited one asks, a deleted one is marked", async () => {
        h.files.set("/home/u/b.txt", "two");
        h.files.set("/home/u/c.txt", "three");
        const model = modelOf();
        const ids: string[] = [];
        for (const path of ["/home/u/a.txt", "/home/u/b.txt", "/home/u/c.txt"]) {
            await model.openFile(path);
            await flush();
            ids.push(tabOf(model).id);
        }
        model.onContentChange("three and typed");
        h.files.set("/home/u/a.txt", "one, later");
        h.files.delete("/home/u/b.txt");
        h.files.set("/home/u/c.txt", "someone else's");
        h.watched.length = 0;

        await reconnect();

        expect(h.watched.sort()).toEqual(["/home/u/a.txt", "/home/u/b.txt", "/home/u/c.txt"]);
        expect((model as any)._contentByTab.get(ids[0])).toBe("one, later");
        expect(model.diskConflicts.isGone(ids[1])).toBe(true);
        expect((model as any)._contentByTab.get(ids[1])).toBe("two");
        expect(model.diskConflicts.has(ids[2])).toBe(true);
        expect((model as any)._contentByTab.get(ids[2])).toBe("three and typed");
    });

    it("are left alone once the pane is closed", async () => {
        const model = modelOf();
        await model.openFile("/home/u/a.txt");
        model.dispose();
        expect(h.reconnect).toEqual([]);
    });
});

describe("a deleted file whose tab holds the only copy", () => {
    const gone = async () => {
        const model = modelOf();
        await model.openFile("/home/u/a.txt");
        h.files.delete("/home/u/a.txt");
        await changedOnDisk(model, "/home/u/a.txt", true);
        return model;
    };

    it("counts as unsaved, so a close or a quit asks", async () => {
        const model = await gone();
        expect(tabOf(model).dirty).toBe(true);
        await changedOnDisk(model, "/home/u/a.txt", true); // reported twice
        expect(tabOf(model).dirty).toBe(true);
    });

    it("is saved again when the file comes back and nothing was typed, showing what it holds now", async () => {
        const model = await gone();
        h.files.set("/home/u/a.txt", "two");
        await changedOnDisk(model, "/home/u/a.txt");
        await flush();
        expect(tabOf(model).dirty).toBe(false);
        expect(model.diskConflicts.has(tabOf(model).id)).toBe(false);
        expect(buffer(model)).toBe("two");
    });

    it("stays unsaved when it was typed in while the file was gone", async () => {
        const model = await gone();
        model.onContentChange("one and typed");
        h.files.set("/home/u/a.txt", "one");
        await changedOnDisk(model, "/home/u/a.txt");
        await flush();
        expect(tabOf(model).dirty).toBe(true);
        expect(buffer(model)).toBe("one and typed");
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

    it("saves the Untitled tab it was asked about, not the one that came to the front meanwhile", async () => {
        const model = modelOf();
        h.files.set("/tmp/scratch-1.md", "");
        await model.openScratch(false);
        model.onContentChange("a note");
        const untitled = model.activeIdAtom()!;
        await model.openFile("/home/u/a.txt");
        await flush();
        expect(await model.saveFileAs("/home/u/kept.txt", true, untitled)).toBeNull();
        await flush();
        expect(h.files.get("/home/u/kept.txt")).toBe("a note");
        expect(snapshot(model.blockId)!.tabs.find((tab) => tab.id === untitled)!.filePath).toContain("kept.txt");
    });

    it("answers with the reason when the tab asked about is no longer an Untitled one", async () => {
        const model = modelOf();
        await model.openFile("/home/u/a.txt");
        await flush();
        expect(await model.saveFileAs("/home/u/kept.txt", true, "closed-meanwhile")).not.toBeNull();
        expect(h.files.has("/home/u/kept.txt")).toBe(false);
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

describe("a save the server refuses", () => {
    it("says why without the command's name, and keeps the text unsaved", async () => {
        const model = modelOf();
        await model.openFile("/home/u/a.txt");
        model.onContentChange("one and typed");
        h.writeError = "writeeditorfile: Permission denied (os error 13)";
        await model.saveFile();
        expect(tabOf(model).loadError).toBe("Save failed: Permission denied (os error 13)");
        expect(tabOf(model).dirty).toBe(true);
        expect(buffer(model)).toBe("one and typed");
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
