// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A file whose read the closed connection took with it still opens, and no late or repeated read replaces newer text.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

interface Ask {
    kind: "probe" | "read" | "places";
    path: string;
    answer: (content?: string) => void;
    fail: (why: string) => void;
}
const h = vi.hoisted(() => ({
    files: new Map<string, string>(),
    /** Whether what the page asks waits for the test, and what is waiting. */
    slow: false,
    asks: [] as Ask[],
    reads: 0,
    watched: [] as string[],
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
vi.mock("@/app/store/domain-store", async (orig) => ({
    ...(await orig<typeof import("@/app/store/domain-store")>()),
    onReconnectRefresh: () => () => {},
}));
vi.mock("@/app/store/srv-info", async (orig) => ({
    ...(await orig<typeof import("@/app/store/srv-info")>()),
    srvPlatform: () => "darwin",
}));
vi.mock("@/app/store/rpc-api", () => {
    const asked = (kind: Ask["kind"], path: string, now: () => string | undefined) =>
        new Promise<string | undefined>((resolve, reject) => {
            if (!h.slow) return resolve(now());
            h.asks.push({ kind, path, answer: (content) => resolve(content ?? now()), fail: (why) => reject(new Error(why)) });
        });
    const specific: Record<string, (c: unknown, req: Record<string, string>) => Promise<unknown>> = {
        FileProbeCommand: async (_c, { path }) => {
            await asked("probe", path, () => "");
            if (path.endsWith(".png")) return { size: 9, mtime: 0, kind: "image", mime: "image/png" };
            return { size: 0, mtime: 0, kind: "text", mime: "text/plain", text: { encoding: "utf-8", bom: "none" } };
        },
        ReadEditorFileCommand: async (_c, { path }) => {
            h.reads++;
            const content = await asked("read", path, () => h.files.get(path));
            if (content === undefined) throw new Error("readeditorfile: No such file or directory (os error 2)");
            return { content };
        },
        WriteEditorFileCommand: async (_c, { path, content }) => {
            h.files.set(path, content);
            return {};
        },
        MoveScratchFileCommand: async (_c, req) => {
            h.files.set(req.destination_path, h.files.get(SCRATCH) ?? "");
            return { file_path: req.destination_path };
        },
        FsPlacesCommand: async () => {
            await asked("places", "", () => "");
            return { home: "/home/u" };
        },
        WatchEditorFileCommand: async (_c, { path }) => void h.watched.push(path),
        CreateScratchFileCommand: async () => ({ file_path: SCRATCH, scratch_id: "scratch-1", display_name: "Untitled-1" }),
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
import { ProtectedFolderGate } from "./editor-protected-gate";

const A = "/home/u/a.txt";
const B = "/home/u/b.txt";
const PICTURE = "/home/u/c.png";
const SCRATCH = "/tmp/scratch-1.md";

let blocks = 0;
const models: EditorViewModel[] = [];
function modelOf(): EditorViewModel {
    const [meta, setMeta] = createSignal<Record<string, unknown>>({});
    const model = new EditorViewModel({
        blockId: `cut${++blocks}`,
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
const tabAt = (model: EditorViewModel, path: string) => snapshot(model.blockId)?.tabs.find((t) => t.filePath === path);
/** The server answers the oldest question of this kind that waits. */
async function answer(kind: Ask["kind"], content?: string): Promise<void> {
    const at = h.asks.findIndex((a) => a.kind === kind);
    expect(at, `a ${kind} is waiting`).toBeGreaterThanOrEqual(0);
    h.asks.splice(at, 1)[0].answer(content);
    await flush();
}
/** The connection closes, and what was asked on it is never answered; then it is back. */
async function cutAndBack(): Promise<void> {
    h.asks.length = 0;
    for (const close of h.closed) close();
    for (const open of h.opened) open();
    await flush();
}
let clock = 0;
/** Long enough after the last click that the next is no double click. */
const later = () => void (clock += 1000);

beforeEach(() => {
    vi.spyOn(Date, "now").mockImplementation(() => 1_800_000_000_000 + clock);
    h.files.clear();
    h.files.set(A, "one");
    h.slow = true;
    h.asks.length = 0;
    h.reads = 0;
    h.watched.length = 0;
    for (const open of h.opened) open();
});
afterEach(async () => {
    h.slow = false;
    for (const ask of h.asks.splice(0)) ask.answer();
    await flush();
    for (const model of models.splice(0)) model.dispose();
    vi.restoreAllMocks();
});

describe("a file being opened when the connection closes", () => {
    it.each(["probe", "read"] as const)("loads by itself once it is back, and is followed (cut off at the %s)", async (at) => {
        const model = modelOf();
        void model.openFile(A);
        await flush();
        if (at === "read") await answer("probe");
        expect(h.asks.map((a) => a.kind)).toEqual([at]);
        await cutAndBack();
        if (at === "probe") await answer("probe");
        await answer("read");
        expect(tabAt(model, A)).toMatchObject({ contentLoaded: true, loadError: null, dirty: false });
        expect(model.contentAtom()).toBe("one");
        expect(h.watched).toEqual([A]);
    });

    it("waits for the connection, however many tries to connect again fail", async () => {
        const model = modelOf();
        void model.openFile(A);
        await flush();
        h.asks.length = 0;
        for (let i = 0; i < 6; i++) {
            for (const close of h.closed) close();
            await flush();
        }
        expect(h.asks).toHaveLength(1);
        for (const open of h.opened) open();
        await answer("probe");
        await answer("read");
        expect(tabAt(model, A)?.contentLoaded).toBe(true);
    });

    it("says it could not load when that happens again and again, and Try again loads it", async () => {
        const model = modelOf();
        void model.openFile(A);
        await flush();
        for (let i = 0; i < 3; i++) await cutAndBack();
        expect(h.asks).toHaveLength(0);
        expect(tabAt(model, A)).toMatchObject({ contentLoaded: false, loadError: "The connection to AgentMux closed while the file was being read." });
        expect(model.loadingAtom()).toBe(false);
        void model.tryLoadAgain();
        await flush();
        expect(model.errorAtom(), "it shows that it loads").toBeNull();
        expect(model.loadingAtom()).toBe(true);
        await answer("probe");
        await answer("read");
        expect(tabAt(model, A)).toMatchObject({ contentLoaded: true, loadError: null });
        expect(h.watched).toEqual([A]);
    });

    it("is not read again once its tab is closed", async () => {
        const model = modelOf();
        void model.openFile(A);
        await flush();
        model.closeTab(tabAt(model, A)!.id);
        await cutAndBack();
        expect(h.asks).toHaveLength(0);
        expect(h.watched).toEqual([]);
    });

    it("is an Untitled document: it loads by itself too", async () => {
        const model = modelOf();
        h.files.set(SCRATCH, "kept");
        void model.openScratch(false);
        await flush();
        await cutAndBack();
        await answer("read");
        expect(tabAt(model, SCRATCH)).toMatchObject({ contentLoaded: true, isScratch: true });
        expect(model.contentAtom()).toBe("kept");
    });
});

describe("the question for the home folder when the connection closes", () => {
    it("is asked again, so no restored tab waits for it", async () => {
        const gate = new ProtectedFolderGate(() => {});
        const held = gate.holdIfProtected("t1", "/home/u/Documents/x.txt");
        await flush();
        await cutAndBack();
        await answer("places");
        expect(await held).toBe(true);
    });

    it("is asked until it is answered: a protected folder is never read without the notice because of cuts", async () => {
        const gate = new ProtectedFolderGate(() => {});
        const held = gate.holdIfProtected("t1", "/home/u/Documents/x.txt");
        await flush();
        for (let i = 0; i < 5; i++) await cutAndBack();
        await answer("places");
        expect(await held).toBe(true);
    });
});

describe("opening a file again while it loads", () => {
    async function openedTwice(): Promise<EditorViewModel> {
        const model = modelOf();
        void model.openFile(A);
        await flush();
        await answer("probe");
        later();
        void model.openFile(A);
        await flush();
        await answer("probe");
        expect(h.asks.map((a) => a.kind)).toEqual(["read", "read"]);
        return model;
    }

    it("starts a fresh read, and the late answer of the first does not replace it", async () => {
        const model = await openedTwice();
        h.asks.splice(1, 1)[0].answer("new");
        await flush();
        expect(model.contentAtom()).toBe("new");
        await answer("read", "old");
        expect(model.contentAtom()).toBe("new");
        expect(tabAt(model, A)?.dirty).toBe(false);
    });

    it("leaves the text alone when the first read fails after the second went through", async () => {
        const model = await openedTwice();
        h.asks.splice(1, 1)[0].answer("new");
        await flush();
        h.asks.splice(0)[0].fail("timeout");
        await flush();
        expect(tabAt(model, A)).toMatchObject({ contentLoaded: true, loadError: null });
    });

    it("leaves a picture alone when the first read fails after the second went through", async () => {
        const model = modelOf();
        void model.openFile(PICTURE);
        await flush();
        later();
        void model.openFile(PICTURE);
        await flush();
        const first = h.asks.shift()!;
        await answer("probe");
        first.fail("timeout");
        await flush();
        expect(tabAt(model, PICTURE)).toMatchObject({ contentLoaded: true, loadError: null });
    });

    it("leaves a file too wide for the Text viewer alone when the first read fails after the second went through", async () => {
        const model = await openedTwice();
        h.asks.splice(1, 1)[0].answer("x".repeat(150_000));
        await flush();
        expect(tabAt(model, A)).toMatchObject({ contentLoaded: true, viewer: "large" });
        h.asks.splice(0)[0].fail("timeout");
        await flush();
        expect(tabAt(model, A)).toMatchObject({ contentLoaded: true, loadError: null });
    });

    it("shows whichever comes first, then the newer one", async () => {
        const model = await openedTwice();
        await answer("read", "old");
        expect(model.contentAtom()).toBe("old");
        await answer("read", "new");
        expect(model.contentAtom()).toBe("new");
    });

    it("never replaces what was typed since", async () => {
        const model = await openedTwice();
        await answer("read", "one");
        model.onContentChange("typed");
        await answer("read", "one");
        expect(tabAt(model, A)?.dirty).toBe(true);
        expect((model as unknown as { _contentByTab: Map<string, string> })._contentByTab.get(tabAt(model, A)!.id)).toBe("typed");
    });

    it("never replaces what was typed and saved since", async () => {
        const model = await openedTwice();
        await answer("read", "one");
        h.slow = false;
        model.onContentChange("typed");
        await model.saveFile();
        expect(h.files.get(A)).toBe("typed");
        await answer("read", "one");
        expect((model as unknown as { _contentByTab: Map<string, string> })._contentByTab.get(tabAt(model, A)!.id)).toBe("typed");
    });

    it("reads once for a double click", async () => {
        const model = modelOf();
        void model.openFile(A);
        void model.openFile(A);
        await flush();
        expect(h.asks).toHaveLength(1);
        await answer("probe");
        await answer("read");
        expect(h.reads).toBe(1);
        expect(tabAt(model, A)?.contentLoaded).toBe(true);
    });
});

describe("a preview tab whose file is replaced while it is still being read", () => {
    /** A is being read in the preview tab when B is opened in it. Returns A's question, still unanswered. */
    async function swapped(at: "probe" | "read"): Promise<{ model: EditorViewModel; first: Ask }> {
        h.files.set(B, "two");
        const model = modelOf();
        void model.openFilePreview(A);
        await flush();
        if (at === "read") await answer("probe");
        const tabId = tabAt(model, A)!.id;
        void model.openFilePreview(B);
        await flush();
        expect(tabAt(model, B)?.id, "the same tab").toBe(tabId);
        expect(h.asks.map((a) => a.path)).toEqual([A, B]);
        return { model, first: h.asks.shift()! };
    }

    it.each(["probe", "read"] as const)("shows no failure of the old file over the new one (at the %s)", async (at) => {
        const { model, first } = await swapped(at);
        await answer("probe");
        await answer("read");
        first.fail("timeout");
        await flush();
        expect(tabAt(model, B)).toMatchObject({ contentLoaded: true, loadError: null });
        expect(model.contentAtom()).toBe("two");
    });

    it("shows none over a picture either", async () => {
        const model = modelOf();
        void model.openFilePreview(A);
        await flush();
        void model.openFilePreview(PICTURE);
        await flush();
        const first = h.asks.shift()!;
        await answer("probe");
        expect(tabAt(model, PICTURE)).toMatchObject({ contentLoaded: true, viewer: "image" });
        first.fail("timeout");
        await flush();
        expect(tabAt(model, PICTURE)?.loadError).toBeNull();
    });

    it("shows none while the new file is still loading, which then loads", async () => {
        const { model, first } = await swapped("read");
        first.fail("timeout");
        await flush();
        expect(tabAt(model, B)).toMatchObject({ contentLoaded: false, loadError: null });
        await answer("probe");
        await answer("read");
        expect(tabAt(model, B)).toMatchObject({ contentLoaded: true, loadError: null });
        expect(model.contentAtom()).toBe("two");
    });

    it("shows the first file when it is clicked again at once, whose read is still under way", async () => {
        const { model, first } = await swapped("read");
        await answer("probe");
        await answer("read");
        expect(model.contentAtom()).toBe("two");
        void model.openFilePreview(A);
        await flush();
        first.answer();
        await flush();
        expect(tabAt(model, A)).toMatchObject({ contentLoaded: true, loadError: null });
        expect(model.contentAtom()).toBe("one");
    });

    it.each(["probe", "read"] as const)("asks only for the new file after a cut (at the %s)", async (at) => {
        const { model } = await swapped(at);
        await cutAndBack();
        expect(h.asks.map((a) => a.path)).toEqual([B]);
        await answer("probe");
        await answer("read");
        expect(tabAt(model, B)).toMatchObject({ contentLoaded: true, loadError: null });
        expect(h.watched).toEqual([B]);
    });
});

describe("Reload when the connection closes", () => {
    it("reads again, but leaves what was typed since and asks", async () => {
        const model = modelOf();
        h.slow = false;
        await model.openFile(A);
        await flush();
        model.onContentChange("mine");
        h.files.set(A, "theirs");
        h.slow = true;
        void model.diskConflicts.reload(tabAt(model, A)!);
        await flush();
        await cutAndBack();
        model.onContentChange("mine, and more");
        await answer("probe");
        h.slow = false;
        await answer("read");
        expect(tabAt(model, A)?.dirty).toBe(true);
        expect((model as unknown as { _contentByTab: Map<string, string> })._contentByTab.get(tabAt(model, A)!.id)).toBe("mine, and more");
        expect(model.diskConflicts.has(tabAt(model, A)!.id)).toBe(true);
    });
});

describe("a Save As whose new file was being shown when the connection closed", () => {
    const KEPT = "/home/u/kept.txt";
    async function savedAs(): Promise<EditorViewModel> {
        const model = modelOf();
        h.files.set(SCRATCH, "");
        h.slow = false;
        await model.openScratch(false);
        model.onContentChange("v1");
        h.slow = true;
        const saved = model.saveFileAs(KEPT);
        await flush();
        expect(h.asks.map((a) => a.path)).toEqual([KEPT]);
        h.asks.length = 0;
        for (const close of h.closed) close();
        expect(await saved).toBeNull();
        return model;
    }

    it("is followed once the connection is back", async () => {
        const model = await savedAs();
        for (const open of h.opened) open();
        await flush();
        await answer("probe");
        await answer("read");
        expect(h.watched).toEqual([KEPT]);
        expect(tabAt(model, KEPT)).toMatchObject({ dirty: false, loadError: null });
    });

    it("is not followed when its tab was closed meanwhile", async () => {
        const model = await savedAs();
        model.closeTab(tabAt(model, KEPT)!.id);
        for (const open of h.opened) open();
        await flush();
        for (const ask of h.asks.splice(0)) ask.answer();
        await flush();
        expect(h.watched).toEqual([]);
    });
});
