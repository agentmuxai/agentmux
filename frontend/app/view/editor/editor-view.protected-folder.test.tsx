// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A tab restored with the pane whose file is in a folder macOS asks the person about (Documents,
 * Desktop, Downloads, iCloud Drive, a volume) is not read at launch: reading it would raise the
 * system prompt with nobody having asked. The pane shows a notice and reads on Open.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";

const h = vi.hoisted(() => ({
    reads: [] as string[],
    lists: [] as string[],
    inflight: new Set<Promise<unknown>>(),
}));

vi.mock("@/app/store/global", async (orig) => ({
    ...(await orig<typeof import("@/app/store/global")>()),
    pushNotification: () => {},
    setActiveTab: () => {},
    settingsAtom: () => ({}),
}));
vi.mock("@/app/store/rpc-api", () => {
    const track = <T,>(p: Promise<T>): Promise<T> => {
        h.inflight.add(p);
        void p.then(
            () => h.inflight.delete(p),
            () => h.inflight.delete(p),
        );
        return p;
    };
    const specific: Record<string, unknown> = {
        FsPlacesCommand: async () => ({ home: "/Users/u", sep: "/", places: [] }),
        GetEditorRootsCommand: async () => ({ home: "/Users/u", drives: [] }),
        FsListCommand: async (_c: unknown, req: { path: string }) => {
            h.lists.push(req.path);
            return { path: req.path, entries: [] };
        },
        FileProbeCommand: async () => ({ size: 0, mtime: 0, kind: "text", mime: "text/plain", text: { encoding: "utf-8", bom: "none" }, read_only: false }),
        ReadEditorFileCommand: (_c: unknown, req: { path: string }) => {
            h.reads.push(req.path);
            return track(Promise.resolve({ content: "hello\n", mtime: 1, size: 1 }));
        },
        LspStartCommand: () => new Promise(() => {}),
    };
    return { RpcApi: new Proxy(specific, { get: (t, k) => (k in t ? t[k as string] : async () => ({})) }) };
});
vi.mock("@/util/clipboard", () => ({ writeText: async () => {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/services", () => ({ WorkspaceService: {} }));
vi.mock("@/app/tab/tab-presets", () => ({ createBlockOnModel: () => {}, waitForLayoutModel: async () => null }));
vi.mock("@/app/store/mps", () => {
    const mock = { muxEventSubscribe: () => () => {} };
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); } } as any);
    return { ...mock, onMuxEvent };
});
vi.mock("./open-from-remote-modal", () => ({ OpenFromRemoteModal: () => null }));
vi.mock("@/app/drag/file-drop", () => ({ registerFileDropTarget: () => () => {} }));
vi.mock("@/app/drag/file-drop-actions", () => ({ notifyDrop: { cantOpen: () => {}, cantMove: () => {} } }));
vi.mock("@/app/util/reveal-block", () => ({ showBlockWithoutFocus: async () => {} }));

import { onSrvInfo } from "@/app/store/srv-info";
import { EditorViewComponent } from "./editor-view";
import { EditorViewModel } from "./editor-model";
import { gatedPlaceOf } from "./editor-protected-gate";

let blocks = 0;
const models: EditorViewModel[] = [];

/** A pane that comes back with one tab on `path`. */
function restoredPane(path: string) {
    const [m, setM] = createSignal<Record<string, unknown>>({
        doctabs: { v: 1, active: 0, tabs: [{ key: path, title: "a.ts", state: { path } }] },
    });
    const ctx: PaneTabHostContext = {
        blockId: `protected${++blocks}`,
        meta: () => m() as MetaType,
        setMeta: async (patch) => void setM({ ...m(), ...patch }),
        isFocused: () => true,
        visibility: () => "active",
    };
    const model = new EditorViewModel(ctx);
    models.push(model);
    const view = render(() => <EditorViewComponent model={model} />);
    return { model, ...view };
}

const settle = async () => {
    for (let i = 0; i < 6; i++) {
        await new Promise((r) => setTimeout(r, 25));
        await Promise.allSettled([...h.inflight]);
    }
};

beforeEach(() => {
    const none = { length: 0, item: () => null, [Symbol.iterator]: function* () {} };
    Range.prototype.getClientRects = () => none as unknown as DOMRectList;
    Range.prototype.getBoundingClientRect = () => new DOMRect();
    h.reads.length = 0;
    h.lists.length = 0;
    localStorage.clear();
});
afterEach(() => {
    cleanup();
    onSrvInfo({ version: "0.0.1", platform: "" });
    for (const m of models.splice(0)) m.dispose();
});

describe("a restored tab in a folder macOS asks about", () => {
    it("is not read and its folders are not listed until the person says Open", async () => {
        const v = restoredPane("/Users/u/Documents/proj/a.ts");
        await settle();
        expect(h.reads).toEqual([]);
        expect(h.lists.filter((p) => p.toLowerCase().includes("/documents"))).toEqual([]);
        expect(gatedPlaceOf(v.model)).toBe("Documents");
        expect(v.container.querySelector(".editor-protected-notice")).not.toBeNull();

        const open = [...v.container.querySelectorAll(".editor-protected-notice button")].find((b) => b.textContent === "Open Documents");
        fireEvent.click(open!);
        await settle();
        expect(h.reads).toEqual(["/Users/u/Documents/proj/a.ts"]);
        expect(gatedPlaceOf(v.model)).toBeNull();
        expect(v.container.querySelector(".editor-protected-notice")).toBeNull();
    });

    it("shows the unsaved text a reload left there, and still reads nothing", async () => {
        const path = "/Users/u/Documents/proj/a.ts";
        const text = "typed before the reload\n";
        sessionStorage.setItem(`agentmux:editor-unsaved:protected${blocks + 1}:${path}`, JSON.stringify({ path, text, hash: "h1" }));
        const v = restoredPane(path);
        await settle();
        expect(v.container.querySelector(".cm-content")?.textContent).toContain("typed before the reload");
        expect(v.model.dirtyAtom()).toBe(true);
        expect(v.container.querySelector(".editor-protected-notice")).toBeNull();
        expect(h.reads).toEqual([]);
    });

    it("is read at once when the server it is on is not a Mac", async () => {
        onSrvInfo({ version: "0.0.1", platform: "linux" });
        const v = restoredPane("/Users/u/Documents/proj/a.ts");
        await settle();
        expect(h.reads).toEqual(["/Users/u/Documents/proj/a.ts"]);
        expect(gatedPlaceOf(v.model)).toBeNull();
    });

    it("is never revealed in the tree by listing the folder, whichever of the roots and the gate arrives first", async () => {
        const v = restoredPane("/Users/u/Documents/proj/a.ts");
        await settle();
        expect(await v.model.treeModel.revealPath("/Users/u/Documents/proj/a.ts")).toBeNull();
        expect(h.lists.filter((p) => p.toLowerCase().includes("/documents"))).toEqual([]);
    });

    it("is read at once when the folder was let in earlier in this release", async () => {
        const { rememberConsentedFolder } = await import("@/util/mac-protected-folders");
        rememberConsentedFolder("/Users/u/Documents");
        const v = restoredPane("/Users/u/Documents/proj/a.ts");
        await settle();
        expect(h.reads).toEqual(["/Users/u/Documents/proj/a.ts"]);
        expect(gatedPlaceOf(v.model)).toBeNull();
    });

    it("is read at once in a folder macOS doesn't ask about", async () => {
        const v = restoredPane("/Users/u/code/a.ts");
        await settle();
        expect(h.reads).toEqual(["/Users/u/code/a.ts"]);
        expect(gatedPlaceOf(v.model)).toBeNull();
    });
});
