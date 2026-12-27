// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Saves of one tab reach the disk in the order they were asked for, and the unsaved mark says what the disk holds.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

interface PendingWrite {
    path: string;
    content: string;
    land: () => void;
    refuse: (why: string) => void;
}
const h = vi.hoisted(() => ({
    files: new Map<string, string>(),
    /** Every write that reached the server, in order. */
    writes: [] as string[],
    /** The writes the server is still busy with. */
    pending: [] as PendingWrite[],
    /** Whether writes wait for the test to land them. */
    slow: false,
    /** When set, a read waits here for the test to fail it. */
    reads: null as null | ((why: string) => void)[],
    closed: [] as (() => void)[],
    opened: [] as (() => void)[],
}));

vi.mock("@/app/store/global", async (orig) => ({
    ...(await orig<typeof import("@/app/store/global")>()),
    pushNotification: () => {},
}));
vi.mock("@/app/store/ws", async (orig) => ({
    ...(await orig<typeof import("@/app/store/ws")>()),
    addWSCloseHandler: (fn: () => void) => void h.closed.push(fn),
    addWSReconnectHandler: (fn: () => void) => void h.opened.push(fn),
}));
vi.mock("@/app/store/rpc-api", () => {
    const specific: Record<string, (c: unknown, req: Record<string, string>) => Promise<unknown>> = {
        FileProbeCommand: async () => ({ size: 0, mtime: 0, kind: "text", mime: "text/plain", text: { encoding: "utf-8", bom: "none" } }),
        ReadEditorFileCommand: async (_c, req) => {
            const { reads } = h;
            if (reads) await new Promise<void>((_, reject) => reads.push((why) => reject(new Error(why))));
            const content = h.files.get(req.path);
            if (content === undefined) throw new Error("readeditorfile: No such file or directory (os error 2)");
            return { content };
        },
        WriteEditorFileCommand: async (_c, { path, content }) => {
            h.writes.push(content);
            if (h.slow) {
                await new Promise<void>((land, reject) => h.pending.push({ path, content, land, refuse: (why) => reject(new Error(why)) }));
            }
            h.files.set(path, content);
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
import { sha256Hex } from "./editor-hash";
import { EditorViewModel } from "./editor-model";

const A = "/home/u/a.txt";
const B = "/home/u/b.txt";

let blocks = 0;
const models: EditorViewModel[] = [];
function modelOf(): EditorViewModel {
    const [meta, setMeta] = createSignal<Record<string, unknown>>({});
    const model = new EditorViewModel({
        blockId: `order${++blocks}`,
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
const tabAt = (model: EditorViewModel, path: string) => snapshot(model.blockId)!.tabs.find((t) => t.filePath === path)!;
/** The server finishes the write of `content`, if it has one. */
async function land(content: string): Promise<void> {
    const at = h.pending.findIndex((w) => w.content === content);
    if (at >= 0) h.pending.splice(at, 1)[0].land();
    await flush();
}
/** A tab on `path` whose save of `text` the server is busy with; `done` is when that save has ended. */
async function savingSlowly(model: EditorViewModel, path: string, text: string): Promise<{ done: Promise<void> }> {
    await model.openFile(path);
    await flush();
    model.onContentChange(text);
    h.slow = true;
    const done = model.saveFile();
    await flush();
    expect(h.pending.map((w) => w.content)).toContain(text);
    return { done };
}

beforeEach(() => {
    h.files.clear();
    h.files.set(A, "a");
    h.files.set(B, "b");
    h.writes.length = 0;
    h.pending.length = 0;
    h.slow = false;
    h.reads = null;
    for (const open of h.opened) open();
});
afterEach(async () => {
    h.slow = false;
    for (const write of h.pending.splice(0)) write.land();
    await flush();
    for (const model of models.splice(0)) model.dispose();
    await flush();
});

describe("two saves of one tab", () => {
    it("leave the last text on the disk when the first write is the slower one", async () => {
        const model = modelOf();
        await savingSlowly(model, A, "v1");
        model.onContentChange("v2");
        void model.saveFile();
        await flush();
        await land("v2");
        await land("v1");
        await land("v2");

        expect(h.files.get(A)).toBe("v2");
        expect(tabAt(model, A).dirty).toBe(false);
        // What the next check compares the disk with.
        expect(tabAt(model, A).contentHash).toBe(await sha256Hex("v2"));
    });

    it("keep the tab unsaved until the last text is on the disk", async () => {
        const model = modelOf();
        await savingSlowly(model, A, "v1");
        model.onContentChange("v2");
        void model.saveFile();
        await land("v1");
        expect(h.files.get(A)).toBe("v1");
        expect(tabAt(model, A).dirty).toBe(true);
        await land("v2");
        expect(tabAt(model, A).dirty).toBe(false);
    });

    it("are one more write however often the save key is pressed meanwhile, with the text as it is then", async () => {
        const model = modelOf();
        await savingSlowly(model, A, "v1");
        for (const text of ["v2", "v3", "v4"]) {
            model.onContentChange(text);
            void model.saveFile();
        }
        await land("v1");
        await land("v4");
        expect(h.writes).toEqual(["v1", "v4"]);
        expect(h.files.get(A)).toBe("v4");
        expect(tabAt(model, A).dirty).toBe(false);
    });

    it("write nothing again when nothing was typed since the first", async () => {
        const model = modelOf();
        const { done: first } = await savingSlowly(model, A, "v1");
        const second = model.saveFile();
        await land("v1");
        await Promise.all([first, second]);
        expect(h.writes).toEqual(["v1"]);
        expect(tabAt(model, A).dirty).toBe(false);
    });

    it("both run when the first is refused", async () => {
        const model = modelOf();
        await savingSlowly(model, A, "v1");
        model.onContentChange("v2");
        void model.saveFile();
        h.pending.splice(0)[0].refuse("writeeditorfile: Permission denied (os error 13)");
        await flush();
        await land("v2");
        expect(h.files.get(A)).toBe("v2");
        expect(tabAt(model, A).dirty).toBe(false);
        expect(tabAt(model, A).loadError).toBeNull();
    });

    it("leave the text unsaved, and say why, when the second is refused", async () => {
        const model = modelOf();
        await savingSlowly(model, A, "v1");
        model.onContentChange("v2");
        void model.saveFile();
        await land("v1");
        h.pending.splice(0)[0].refuse("writeeditorfile: Permission denied (os error 13)");
        await flush();
        expect(h.files.get(A)).toBe("v1");
        expect(tabAt(model, A).dirty).toBe(true);
        expect(tabAt(model, A).loadError).toBe("Save failed: Permission denied (os error 13)");
    });
});

describe("a save that waits for another", () => {
    it("saves its own tab, not the one that came to the front meanwhile", async () => {
        const model = modelOf();
        await savingSlowly(model, A, "v1");
        model.onContentChange("v2");
        void model.saveFile();
        await model.openFile(B);
        await flush();
        await land("v1");
        await land("v2");
        expect(h.files.get(A)).toBe("v2");
        expect(h.files.get(B)).toBe("b");
        expect(tabAt(model, A).dirty).toBe(false);
    });

    it("writes nothing for a tab closed meanwhile", async () => {
        const model = modelOf();
        await savingSlowly(model, A, "v1");
        model.onContentChange("v2");
        const second = model.saveFile();
        model.confirmDirtyClose = (_tab, close) => close();
        model.closeTab(tabAt(model, A).id);
        await land("v1");
        await second;
        expect(h.writes).toEqual(["v1"]);
        expect(h.files.get(A)).toBe("v1");
    });

    it("does not hold up another tab's save", async () => {
        const model = modelOf();
        await savingSlowly(model, A, "a1");
        await model.openFile(B);
        await flush();
        model.onContentChange("b1");
        void model.saveFile();
        await flush();
        await land("b1");
        expect(h.files.get(B)).toBe("b1");
        expect(h.files.get(A)).toBe("a");
    });
});

describe("Save and continue", () => {
    it("waits for a save under way and then writes what was typed since", async () => {
        const model = modelOf();
        await savingSlowly(model, A, "v1");
        model.onContentChange("v2");
        const saved = model.saveUnsaved();
        await flush();
        await land("v2");
        await land("v1");
        await land("v2");
        expect(await saved).toBeNull();
        expect(h.files.get(A)).toBe("v2");
        expect(tabAt(model, A).dirty).toBe(false);
    });
});

describe("Save As", () => {
    it("is followed by a save to the new file, not to the Untitled one", async () => {
        const model = modelOf();
        h.files.set("/tmp/scratch-1.md", "");
        await model.openScratch(false);
        model.onContentChange("v1");
        h.slow = true;
        const saveAs = model.saveFileAs("/home/u/kept.txt");
        await flush();
        model.onContentChange("v2");
        void model.saveFile();
        await flush();
        await land("v2");
        await land("v1");
        expect(await saveAs).toBeNull();
        await flush();
        await land("v2");
        expect(h.files.get("/home/u/kept.txt")).toBe("v2");
        expect(tabAt(model, "/home/u/kept.txt").dirty).toBe(false);
    });

    it("asked for twice writes the first file only, and says so for the second", async () => {
        const model = modelOf();
        h.files.set("/tmp/scratch-1.md", "");
        await model.openScratch(false);
        model.onContentChange("v1");
        h.slow = true;
        const first = model.saveFileAs("/home/u/one.txt");
        const second = model.saveFileAs("/home/u/two.txt");
        await flush();
        await land("v1");
        await land("v1");
        expect(await first).toBeNull();
        expect(await second).toBe("That tab is no longer an Untitled document");
        expect(h.files.has("/home/u/two.txt")).toBe(false);
    });
});

describe("a save whose answer never comes, because the connection to the server closed", () => {
    const connectionCloses = () => {
        for (const close of h.closed) close();
        h.pending.length = 0;
    };

    it("ends, keeps the text unsaved and says so", async () => {
        const model = modelOf();
        const { done } = await savingSlowly(model, A, "v1");
        connectionCloses();
        await done;
        expect(tabAt(model, A).dirty).toBe(true);
        expect(tabAt(model, A).loadError).toBe(
            "Save failed: the connection to AgentMux closed before the save was confirmed. Your changes are still in this tab."
        );
    });

    it("does not hold up the saves after it", async () => {
        const model = modelOf();
        await savingSlowly(model, A, "v1");
        model.onContentChange("v2");
        void model.saveFile();
        connectionCloses();
        await flush();
        await land("v2");
        expect(h.files.get(A)).toBe("v2");
        expect(tabAt(model, A).dirty).toBe(false);
        expect(tabAt(model, A).loadError).toBeNull();
    });

    it("does not hold up the saves after it when the connection was replaced and nobody saw it close", async () => {
        const model = modelOf();
        const { done } = await savingSlowly(model, A, "v1");
        model.onContentChange("v2");
        void model.saveFile();
        h.pending.length = 0;
        for (const open of h.opened) open(); // a restarted server's address, before the old socket was seen closing
        await done;
        await flush();
        await land("v2");
        expect(h.files.get(A)).toBe("v2");
        expect(tabAt(model, A).dirty).toBe(false);
        expect(tabAt(model, A).loadError).toBeNull();
    });

    it("is not taken for somebody else's change when it did reach the disk", async () => {
        const model = modelOf();
        const { done } = await savingSlowly(model, A, "v1");
        h.files.set(A, "v1");
        connectionCloses();
        await done;
        model.onContentChange("v2");
        void model.saveFile();
        await flush();
        expect(model.diskConflicts.has(tabAt(model, A).id)).toBe(false);
        await land("v2");
        expect(h.files.get(A)).toBe("v2");
        expect(tabAt(model, A).dirty).toBe(false);
    });

    it("is not taken for somebody else's change either when a later save was lost before it reached the disk", async () => {
        const model = modelOf();
        const { done } = await savingSlowly(model, A, "v1");
        h.files.set(A, "v1");
        connectionCloses();
        await done;
        for (const open of h.opened) open();
        const { done: second } = await savingSlowly(model, A, "v2");
        connectionCloses();
        await second;
        model.onContentChange("v3");
        void model.saveFile();
        await flush();
        expect(model.diskConflicts.has(tabAt(model, A).id)).toBe(false);
        await land("v3");
        expect(h.files.get(A)).toBe("v3");
        expect(tabAt(model, A).dirty).toBe(false);
    });

    it("still asks when somebody else changed the file meanwhile", async () => {
        const model = modelOf();
        const { done } = await savingSlowly(model, A, "v1");
        connectionCloses();
        await done;
        h.files.set(A, "somebody else's");
        await model.saveFile();
        expect(model.diskConflicts.has(tabAt(model, A).id)).toBe(true);
        expect(h.files.get(A)).toBe("somebody else's");
    });

    it("asks nothing when its own look at the file fails after a newer save went through", async () => {
        const model = modelOf();
        await model.openFile(A);
        await flush();
        model.onContentChange("v1");
        const reads: ((why: string) => void)[] = [];
        h.reads = reads;
        const first = model.saveFile();
        await flush();
        expect(reads).toHaveLength(1);
        connectionCloses();
        await first;
        for (const open of h.opened) open();
        h.reads = null;
        model.onContentChange("v2");
        await model.saveFile();
        expect(h.files.get(A)).toBe("v2");
        reads[0]("timeout");
        await flush();
        expect(model.diskConflicts.has(tabAt(model, A).id)).toBe(false);
        expect(tabAt(model, A).dirty).toBe(false);
        expect(tabAt(model, A).loadError).toBeNull();
    });

    it("says nothing more about a Save As once a newer one went through", async () => {
        const model = modelOf();
        h.files.set("/tmp/scratch-1.md", "");
        await model.openScratch(false);
        model.onContentChange("v1");
        h.slow = true;
        const first = model.saveFileAs("/home/u/kept.txt");
        await flush();
        const [old] = h.pending.splice(0);
        connectionCloses();
        expect(await first).toContain("the connection to AgentMux closed");
        for (const open of h.opened) open();
        h.slow = false;
        expect(await model.saveFileAs("/home/u/kept.txt")).toBeNull();
        old.refuse("timeout");
        await flush();
        expect(tabAt(model, "/home/u/kept.txt").loadError).toBeNull();
        expect(tabAt(model, "/home/u/kept.txt").dirty).toBe(false);
    });

    it("ends quietly when its pane is gone by then: the page goes on to connect again", async () => {
        const model = modelOf();
        const { done } = await savingSlowly(model, A, "v1");
        const other = modelOf();
        const { done: second } = await savingSlowly(other, B, "b1");
        model.dispose();
        expect(connectionCloses).not.toThrow();
        await Promise.all([done, second]);
        expect(tabAt(other, B).loadError).toContain("the connection to AgentMux closed");
    });

    it("waits when it was asked for while the connection was down: it is sent once that is back", async () => {
        const model = modelOf();
        connectionCloses();
        const { done } = await savingSlowly(model, A, "v1");
        for (const close of h.closed) close(); // a try to connect again that failed
        await flush();
        expect(tabAt(model, A).loadError).toBeNull();
        await land("v1");
        await done;
        expect(h.files.get(A)).toBe("v1");
        expect(tabAt(model, A).dirty).toBe(false);
    });
});
