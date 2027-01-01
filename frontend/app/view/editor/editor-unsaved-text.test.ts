// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Unsaved Editor text is there again after a reload of the page, and nowhere once it is saved, discarded or closed. */

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";

const h = vi.hoisted(() => ({ inWindow: [] as string[], unloaded: false, files: new Map<string, string>(), gone: false, reads: [] as string[], watched: [] as string[], written: [] as Record<string, unknown>[] }));

vi.mock("@/app/store/global", () => ({
    pushNotification: () => {},
    setActiveTab: () => {},
    workspace: () => ({ tabids: ["tab-1"] }),
    useBlockAtom: (_blockId: string, _key: string, make: () => unknown) => createRoot(() => make()),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        FileProbeCommand: async () => ({ size: 1, mtime: 0, kind: "text", mime: "text/plain", text: { encoding: "utf-8", bom: "none" }, read_only: false }),
        ReadEditorFileCommand: async (_c: unknown, req: { path: string }) => {
            h.reads.push(req.path);
            const content = h.files.get(req.path);
            if (content === undefined) throw new Error(`no such file: ${req.path}`);
            return { content, read_only: false, encoding: "UTF-16LE", bom: "utf16le", line_ending: "crlf" };
        },
        WriteEditorFileCommand: async (_c: unknown, req: { path: string; content: string }) => {
            h.written.push(req);
            h.files.set(req.path, req.content);
        },
        WatchEditorFileCommand: async (_c: unknown, req: { path: string }) => void h.watched.push(req.path),
        UnwatchEditorFileCommand: async () => {},
        FsPlacesCommand: async () => ({ home: "/home/u" }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/services", () => ({ WorkspaceService: {} }));
vi.mock("@/app/tab/tab-presets", () => ({ createBlockOnModel: () => {}, waitForLayoutModel: async () => null }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {}, muxEventSubscribe: () => () => {} }));
vi.mock("@/app/drag/file-drop", () => ({ registerFileDropTarget: () => () => {} }));
vi.mock("@/app/drag/file-drop-actions", () => ({ notifyDrop: { cantOpen: () => {}, cantMove: () => {} } }));
vi.mock("@/app/util/reveal-block", () => ({ showBlockWithoutFocus: async () => {} }));
vi.mock("@/app/store/mos", async (original) => ({
    ...(await original<typeof import("@/app/store/mos")>()),
    getObjectValue: () => (h.unloaded ? null : { blockids: h.inWindow }),
    reloadMuxObject: async (oref: string) => {
        if (h.gone) throw new Error(`not found: ${oref}`);
        return {};
    },
}));

import { snapshot, unregisterEditorPane } from "@/app/store/editor-pane-state-store";
import { EditorViewModel } from "./editor-model";
import { confirmClosingUnsaved, registerUnsavedEditor, UnsavedQuestion, unsavedBlocks } from "./editor-unsaved";
import { blocksWithUnsavedText, dropUnsavedText, resetUnsavedTextForTests, unsavedTextOf } from "./editor-unsaved-text";

const A = "/repo/a.ts";
const B = "/repo/b.ts";
const [meta, setMeta] = createSignal<Record<string, unknown>>({});
let live: EditorViewModel[] = [];

function pane(): EditorViewModel {
    const ctx: PaneTabHostContext = {
        blockId: "pane-1",
        meta: () => meta() as MetaType,
        setMeta: async (patch) => void setMeta({ ...meta(), ...patch }),
        isFocused: () => true,
        visibility: () => "active",
    };
    const model = new EditorViewModel(ctx);
    live.push(model);
    return model;
}

/** What a reload does: the page says it is going, everything in memory is gone, and the pane is built again. */
function reload(): EditorViewModel {
    pageGoes();
    return pane();
}
function pageGoes(): void {
    window.dispatchEvent(new Event("pagehide"));
    resetUnsavedTextForTests();
    unregisterEditorPane("pane-1");
}

const tabs = () => snapshot("pane-1")?.tabs ?? [];
const recordHas = (path: string) => () => expect(JSON.stringify(meta().doctabs ?? null)).toContain(path);

/** A pane showing `path`, typed into and not saved. */
async function typed(path: string, text: string, model = pane()): Promise<EditorViewModel> {
    await model.openFile(path);
    await vi.waitFor(() => expect(tabs().find((tab) => tab.filePath === path)?.contentLoaded).toBe(true));
    model.onContentChange(text);
    await vi.waitFor(recordHas(path));
    return model;
}

beforeEach(() => {
    sessionStorage.clear();
    setMeta({});
    h.files = new Map([
        [A, "one\n"],
        [B, "two\n"],
    ]);
    h.reads = [];
    h.watched = [];
    h.written = [];
    h.inWindow = ["pane-1"];
    h.unloaded = false;
});
afterEach(() => {
    for (const model of live) model.dispose();
    live = [];
    resetUnsavedTextForTests();
});

describe("a reload with unsaved Editor text", () => {
    it("brings the text back with its unsaved mark, and saves it the way the file was", async () => {
        await typed(A, "one, edited\n");
        const back = reload();
        expect(tabs()).toMatchObject([{ filePath: A, dirty: true, contentLoaded: true }]);
        expect(back.contentAtom()).toBe("one, edited\n");
        await vi.waitFor(() => expect(h.watched.filter((path) => path === A)).toHaveLength(2));
        expect(back.contentAtom()).toBe("one, edited\n");
        expect(back.diskConflicts.has(tabs()[0].id)).toBe(false);

        await back.saveFile();
        expect(h.written).toMatchObject([{ path: A, content: "one, edited\n", encoding: "UTF-16LE", bom: "utf16le", line_ending: "crlf" }]);
        expect(blocksWithUnsavedText()).toEqual([]);
    });

    it("asks Reload or Keep mine when the file changed meanwhile", async () => {
        await typed(A, "one, edited\n");
        pageGoes();
        h.files.set(A, "changed by an agent\n");
        const back = pane();
        await vi.waitFor(() => expect(back.diskConflicts.has(tabs()[0].id)).toBe(true));
        expect(back.contentAtom()).toBe("one, edited\n");
    });

    it("keeps the text when the file is gone", async () => {
        await typed(A, "one, edited\n");
        pageGoes();
        h.files.delete(A);
        const back = pane();
        await vi.waitFor(() => expect(h.reads.filter((path) => path === A)).toHaveLength(2));
        expect(back.contentAtom()).toBe("one, edited\n");
        expect(back.errorAtom()).toBeNull();
    });

    it("keeps the text of the tabs behind, without reading their files until they are shown", async () => {
        const first = await typed(A, "one, edited\n");
        await typed(B, "two, edited\n", first);
        h.reads = [];
        const back = reload();
        expect(tabs().map((tab) => tab.dirty)).toEqual([true, true]);
        await vi.waitFor(() => expect(h.reads).toEqual([B]));
        back.switchTab(tabs()[0].id);
        expect(back.contentAtom()).toBe("one, edited\n");
        await vi.waitFor(() => expect(h.reads).toEqual([B, A]));
        expect(back.contentAtom()).toBe("one, edited\n");
    });

    it("outlives two reloads, the second before anything is typed", async () => {
        await typed(A, "one, edited\n");
        reload();
        expect(reload().contentAtom()).toBe("one, edited\n");
    });

    it("opens the file again when the pane's record did not have it yet", async () => {
        await typed(A, "one, edited\n");
        pageGoes();
        setMeta({});
        expect(pane().contentAtom()).toBe("one, edited\n");
        expect(tabs()).toMatchObject([{ filePath: A, dirty: true }]);
    });
});

describe("a reload just after a file was opened", () => {
    /** The pane's record has the file it was opened on and not its tabs yet. */
    async function reloadedWithOnlyTheFile(meanwhile = () => {}): Promise<EditorViewModel> {
        await typed(A, "one, edited\n");
        pageGoes();
        meanwhile();
        setMeta({ file: A });
        h.reads = [];
        return pane();
    }
    const settled = async () => {
        await vi.waitFor(() => expect(h.reads).toContain(A));
        await new Promise((r) => setTimeout(r, 50));
    };

    it("does not read the file over the text that came back", async () => {
        const back = await reloadedWithOnlyTheFile();
        await settled();
        expect(back.contentAtom()).toBe("one, edited\n");
        expect(tabs()).toMatchObject([{ filePath: A, dirty: true }]);
    });

    it("shows no load error over it when the file is gone", async () => {
        const back = await reloadedWithOnlyTheFile(() => h.files.delete(A));
        await settled();
        expect(back.contentAtom()).toBe("one, edited\n");
        expect(back.errorAtom()).toBeNull();
    });
});

describe("the kept text goes", () => {
    const kept = async () => {
        const model = await typed(A, "a secret\n");
        window.dispatchEvent(new Event("pagehide"));
        expect(unsavedTextOf("pane-1")).toMatchObject([{ path: A, text: "a secret\n" }]);
        return model;
    };
    const nothingKept = () => expect(Object.values({ ...sessionStorage }).join()).not.toContain("a secret");

    it("at once when the tab is saved", async () => {
        const model = await kept();
        await model.saveFile();
        nothingKept();
    });

    it("at once when the edits are discarded with the tab", async () => {
        const model = await kept();
        model.confirmDirtyClose = (_tab, discard) => discard();
        model.closeTab(tabs()[0].id);
        expect(tabs()).toEqual([]);
        nothingKept();
    });

    it("once the pane has closed", async () => {
        const model = await kept();
        vi.useFakeTimers();
        h.inWindow = [];
        model.dispose();
        await vi.advanceTimersByTimeAsync(10_000);
        vi.useRealTimers();
        nothingKept();
    });

    /** Asks as a close does, and gives the Editor's answer. */
    async function answered(model: EditorViewModel, discard: boolean, ids = ["pane-1"]): Promise<boolean> {
        const closing = confirmClosingUnsaved(ids, async () => {});
        await vi.waitFor(() => expect(model.unsavedQuestion.names()).toEqual(["a.ts"]));
        model.unsavedQuestion.answer(discard);
        return closing;
    }

    it("at once when a close answered with discard takes the pane", async () => {
        const model = await kept();
        expect(await answered(model, true)).toBe(true);
        h.inWindow = [];
        model.dispose();
        nothingKept();
        expect(unsavedBlocks()).toEqual([]);
    });

    it("but not when another pane answered Keep editing", async () => {
        const model = await kept();
        const other = new UnsavedQuestion();
        const unregister = registerUnsavedEditor("pane-2", { names: () => ["b.ts"], question: other });
        const closing = answered(model, true, ["pane-1", "pane-2"]);
        await vi.waitFor(() => expect(other.names()).toEqual(["b.ts"]));
        other.answer(false);
        expect(await closing).toBe(false);
        unregister();
        model.dispose();
        expect(unsavedTextOf("pane-1")).toMatchObject([{ path: A, text: "a secret\n" }]);
    });

    it("but not what is typed after a discard whose close did not happen", async () => {
        const model = await kept();
        expect(await answered(model, true)).toBe(true);
        model.onContentChange("a secret\nand more\n");
        model.dispose();
        expect(unsavedTextOf("pane-1")).toMatchObject([{ path: A, text: "a secret\nand more\n" }]);
    });

    it("not while a window tab is not loaded, and then once the pane proves gone", async () => {
        const model = await kept();
        vi.useFakeTimers();
        h.inWindow = [];
        h.unloaded = true;
        model.dispose();
        await vi.advanceTimersByTimeAsync(10_000);
        expect(unsavedTextOf("pane-1")).toHaveLength(1);
        h.unloaded = false;
        await vi.advanceTimersByTimeAsync(10_000);
        vi.useRealTimers();
        nothingKept();
    });

    it("when this page is about to be another window", async () => {
        await kept();
        dropUnsavedText();
        nothingKept();
    });

    it("from the old name when the file is renamed", async () => {
        const model = await kept();
        const { dispatch } = await import("@/app/store/editor-pane-state-store");
        dispatch("pane-1", { type: "RenameFile", oldPath: A, newPath: "/repo/c.ts" });
        window.dispatchEvent(new Event("pagehide"));
        expect(unsavedTextOf("pane-1").map((text) => text.path)).toEqual(["/repo/c.ts"]);
        model.dispose();
    });
});

describe("text that can't be kept", () => {
    const leaving = () => {
        const event = new Event("beforeunload", { cancelable: true });
        window.dispatchEvent(event);
        return event.defaultPrevented;
    };

    it("has the browser ask before the page goes, and only then", async () => {
        const model = await typed(A, "one, edited\n");
        expect(leaving()).toBe(false);
        const full = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
            throw new DOMException("full", "QuotaExceededError");
        });
        model.onContentChange("one, edited again\n");
        expect(leaving()).toBe(true);
        full.mockRestore();
        expect(leaving()).toBe(false);
        model.onContentChange("x".repeat(2_000_001));
        expect(leaving()).toBe(true);
    });
});

describe("a close after a reload", () => {
    it("still asks about text in a pane that was not shown since", async () => {
        await typed(A, "one, edited\n");
        pageGoes();
        for (const model of live.splice(0)) model["_disposeUnsaved"]();
        expect(unsavedBlocks()).toEqual(["pane-1"]);
        expect(unsavedBlocks(["pane-1", "pane-2"])).toEqual(["pane-1"]);
        // Showing the pane builds its Editor.
        const closing = confirmClosingUnsaved(["pane-1"], async () => void setTimeout(pane, 20));
        await vi.waitFor(() => expect(live[0]?.unsavedQuestion.names()).toEqual(["a.ts"]));
        live[0].unsavedQuestion.answer(false);
        expect(await closing).toBe(false);
    });

    /** A reload, then a close of a pane whose Editor never gets built. */
    async function closedUnbuilt(gone: boolean): Promise<boolean> {
        await typed(A, "one, edited\n");
        pageGoes();
        for (const model of live.splice(0)) model["_disposeUnsaved"]();
        h.gone = gone;
        vi.useFakeTimers();
        try {
            const closing = confirmClosingUnsaved(["pane-1"], async () => {});
            await vi.advanceTimersByTimeAsync(6000);
            return await closing;
        } finally {
            vi.useRealTimers();
            h.gone = false;
        }
    }

    it("does not close over kept text when the pane's Editor never comes", async () => {
        expect(await closedUnbuilt(false)).toBe(false);
        expect(unsavedTextOf("pane-1").map((kept) => kept.text)).toEqual(["one, edited\n"]);
    });

    it("goes ahead, and forgets the text, when the pane is not there any more", async () => {
        expect(await closedUnbuilt(true)).toBe(true);
        expect(unsavedTextOf("pane-1")).toEqual([]);
    });
});

/** A minimize beside another pane, or a drag of its tab, builds the pane again in the same window. */
describe("a pane that moves takes its unsaved text along", () => {
    const moved = (model: EditorViewModel) => {
        expect(model.contentAtom()).toBe("one, edited\n");
        expect(tabs()).toMatchObject([{ filePath: A, dirty: true }]);
    };

    it("when the old Editor goes before the new one is built", async () => {
        (await typed(A, "one, edited\n")).dispose();
        moved(pane());
    });

    it("when the new Editor is built before the old one goes, as from a maximized pane", async () => {
        const old = await typed(A, "one, edited\n");
        const next = pane();
        old.dispose();
        moved(next);
        next.onContentChange("one, edited again\n");
        window.dispatchEvent(new Event("pagehide"));
        expect(unsavedTextOf("pane-1")).toMatchObject([{ path: A, text: "one, edited again\n" }]);
    });

    it("also when its new Editor is built only later, as in a window tab not shown yet", async () => {
        const old = await typed(A, "one, edited\n");
        vi.useFakeTimers();
        old.dispose();
        await vi.advanceTimersByTimeAsync(60_000);
        vi.useRealTimers();
        moved(pane());
    });
});
