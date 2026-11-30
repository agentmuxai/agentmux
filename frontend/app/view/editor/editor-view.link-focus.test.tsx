// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
/**
 * A link's file in the Editor (docs/specs/SPEC_DEEP_LINK_FOCUS_2026_11_30.md step 8, F9): the Editor's text is already
 * the pane's default focus, so the link claims nothing. The link's plan opens the real view over a real EditorViewModel
 * and real CodeMirror; focusing the pane as the focus manager does puts the caret in the text, on the link's line, and
 * a key press leaves that default as it is.
 */

import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";

// A real CodeMirror mounts and settles: a loaded machine runs past the 5 s default.
vi.setConfig({ testTimeout: 30_000 });

const h = vi.hoisted(() => ({ files: new Map<string, string>() }));

vi.mock("@/app/store/global", async (orig) => ({
    ...(await orig<typeof import("@/app/store/global")>()),
    pushNotification: () => {},
    setActiveTab: () => {},
    useBlockAtom: (_blockId: string, _key: string, make: () => unknown) => createRoot(() => make()),
}));
vi.mock("@/app/store/rpc-api", () => {
    const specific: Record<string, (c: unknown, req: any) => unknown> = {
        GetEditorRootsCommand: async () => ({ home: "/home/u", drives: [] }),
        ListEditorDirCommand: async (_c, req) => ({ path: req.path, entries: [] }),
        FileProbeCommand: async () => ({ size: 0, mtime: 0, kind: "text", mime: "text/plain", text: { encoding: "utf-8", bom: "none" }, read_only: false }),
        ReadEditorFileCommand: async (_c, req) => ({ content: h.files.get(req.path) ?? "", mtime: 1, size: 1, read_only: false }),
    };
    return { RpcApi: new Proxy(specific, { get: (t, k: string) => (k in t ? t[k] : async () => ({})) }) };
});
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
vi.mock("./lsp/lsp-client", () => ({
    LspClient: class {
        onStateChange() {
            return () => {};
        }
        async start() {
            return false;
        }
        getState() {
            return { kind: "missing", language: "", installCommand: "", docsUrl: "" };
        }
        getWorkspaceRoot() {
            return "/home/u";
        }
        getOpenedFileUri() {
            return null;
        }
        async didOpen() {}
        async didChange() {}
        async didClose() {}
        async dispose() {}
    },
}));
vi.mock("./lsp/lsp-extensions", () => ({ lspDiagnosticsExtension: () => [[], () => {}] }));

import { isPlanProblem, planDestination, type PanePlan } from "@/app/deeplinks/destination-meta";
import { parseLink } from "@/app/deeplinks/parse";
import { focusClaimedAway, focusHeldPlace } from "@/util/link-focus";
import { EditorViewComponent } from "./editor-view";
import { EditorViewModel } from "./editor-model";

const models: EditorViewModel[] = [];
afterEach(() => {
    cleanup();
    for (const m of models.splice(0)) m.dispose();
});

function plan(link: string): PanePlan {
    const read = parseLink(link);
    if (read.ok === false) throw new Error(`${link}: ${read.code}`);
    const p = planDestination(read.link);
    if (isPlanProblem(p)) throw new Error(`${link}: ${p.text}`);
    return p;
}

/** The Editor a link's plan opens, in a block. */
function mountLinked(meta: Record<string, unknown>) {
    const [m, setM] = createSignal<Record<string, unknown>>(meta);
    const ctx: PaneTabHostContext = {
        blockId: "ed1",
        meta: () => m() as MetaType,
        setMeta: async (patch) => void setM({ ...m(), ...patch }),
        isFocused: () => true,
        visibility: () => "active",
    };
    const model = new EditorViewModel(ctx);
    models.push(model);
    render(() => (
        <div data-blockid="ed1">
            <input id="ed1-dummy-focus" class="dummy-focus" />
            <EditorViewComponent model={model} />
        </div>
    ));
    return model;
}

describe("a link's file in the Editor (step 8)", () => {
    it("claims nothing: the text is the pane's default focus, on the link's line, and a key leaves it so", async () => {
        h.files.set("/home/u/notes.md", "one\ntwo\nthree\nfour\n");
        const p = plan(`agentmux://editor/${encodeURIComponent("/home/u/notes.md")}?line=3`);
        expect(p.view).toBe("editor");
        expect(p.focusMeta["deeplink:claim"]).toBeUndefined();

        const model = mountLinked(p.meta);
        await waitFor(() => {
            const cm = model.cmViewRef.current;
            expect(cm?.state.doc.toString()).toBe("one\ntwo\nthree\nfour\n");
            expect(cm!.state.doc.lineAt(cm!.state.selection.main.head).number).toBe(3);
        });
        const cm = model.cmViewRef.current!;
        // The pane focused as the focus manager does: no claim holds it, the view's own target takes it.
        expect(focusHeldPlace("ed1")).toBe(false);
        (document.activeElement as HTMLElement | null)?.blur();
        expect(model.giveFocus()).toBe(true);
        expect(cm.hasFocus).toBe(true);
        expect(focusClaimedAway(cm.contentDOM)).toBe(false);
        expect(cm.state.doc.lineAt(cm.state.selection.main.head).number).toBe(3);

        // A key press changes nothing about the pane's default: focused again, the text still takes it.
        document.dispatchEvent(new KeyboardEvent("keydown"));
        (document.activeElement as HTMLElement | null)?.blur();
        expect(model.giveFocus()).toBe(true);
        expect(cm.hasFocus).toBe(true);
    });
});
