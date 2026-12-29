// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Files pane against a fake srv: listing and paging, navigation and
 * history, the keyboard, operations with undo, live updates, the macOS
 * prompt gate, and OpenFiles' selection request.
 * docs/specs/SPEC_FILE_BROWSER_PANE_2026_10_01.md §5–§9, §11.
 */

import { deriveBuiltin } from "@/app/backdrop/builtins";
import type { ResolvedBackdrop } from "@/app/backdrop/meta";
import { PaneBackdropContext } from "@/app/backdrop/pane-fit";
import { contrastRatio } from "@/app/block/pane-color-scheme";
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import type { FsEntry } from "@/types/rpc/FsEntry";

const h = vi.hoisted(() => {
    const state = {
        dirs: new Map<string, unknown[]>(),
        errors: new Map<string, { kind: string; message: string }>(),
        pageSize: 0,
        handlers: [] as ((event: unknown) => void)[],
        byType: new Map<string, ((event: unknown) => void)[]>(),
    };
    const rpc = {
        FsPlacesCommand: vi.fn(async () => ({
            home: "C:\\Users\\a",
            sep: "\\",
            places: [
                { id: "home", label: "Home", path: "C:\\Users\\a", kind: "home" },
                { id: "documents", label: "Documents", path: "C:\\Users\\a\\Documents", kind: "known" },
                { id: "c", label: "C:", path: "C:\\", kind: "drive" },
            ],
        })),
        FsListCommand: vi.fn(async (_c: unknown, req: { path: string; cursor?: string }) => {
            const err = state.errors.get(req.path);
            if (err) return { path: req.path, entries: [], error: err };
            const all = state.dirs.get(req.path) ?? [];
            const start = req.cursor ? Number(req.cursor) : 0;
            const size = state.pageSize || all.length || 1;
            const end = start + size;
            return { path: req.path, entries: all.slice(start, end), cursor: end < all.length ? String(end) : undefined };
        }),
        FsWatchCommand: vi.fn(async () => ({ watch_id: "w1" })),
        FsUnwatchCommand: vi.fn(async () => ({})),
        FsRenameCommand: vi.fn(async (_c: unknown, req: { path: string; new_name: string }) => ({
            new_path: req.path.replace(/[^\\]+$/, req.new_name),
        })),
        FsCreateCommand: vi.fn(async (_c: unknown, req: { parent: string; name: string }) => ({ path: `${req.parent}\\${req.name}` })),
        FsTrashCommand: vi.fn(async (_c: unknown, req: { paths: string[] }) => ({ results: req.paths.map((path) => ({ path, ok: true })) })),
        FsRestoreCommand: vi.fn(async (_c: unknown, req: { paths: string[] }) => ({ results: req.paths.map((path) => ({ path, ok: true })) })),
        FsDeleteCommand: vi.fn(async (_c: unknown, req: { paths: string[] }) => ({ results: req.paths.map((path) => ({ path, ok: true })) })),
        FsOpenCommand: vi.fn(async () => ({})),
        FsGitStatusCommand: vi.fn<(client: unknown, req: { path: string }) => Promise<Record<string, unknown>>>(async () => ({ in_repo: false, entries: [], changes: 0 })),
        FsOpStartCommand: vi.fn<(client: unknown, req: Record<string, unknown>) => Promise<unknown>>(async () => ({ op_id: "op1" })),
        FsOpResolveCommand: vi.fn<(client: unknown, req: Record<string, unknown>) => Promise<unknown>>(async () => ({})),
        FsOpCancelCommand: vi.fn<(client: unknown, req: Record<string, unknown>) => Promise<unknown>>(async () => ({})),
        FsRevealCommand: vi.fn(async () => ({})),
        ListNamedAgentsCommand: vi.fn(async () => [
            { instance_name: "korp", definition_name: "korp", definition_id: "def-korp", working_directory: "C:\\Users\\a\\.agentmux\\agents\\korp" },
            { instance_name: "loap", definition_name: "loap", definition_id: "def-loap", working_directory: "C:\\Users\\a\\.agentmux\\agents\\loap" },
        ]),
        RemotesListCommand: vi.fn(async () => [
            { name: "user@box", kind: "ssh", sources: ["recent"], settings: {} },
            { name: "wsl://Ubuntu", kind: "wsl", sources: ["wsl"], settings: {} },
        ]),
        GetAgentContentCommand: vi.fn(async (_c: unknown, req: { agent_id: string }) =>
            req.agent_id === "def-korp" ? { agent_id: req.agent_id, content_type: "ui:color", content: "#22c55e", updated_at: 0 } : null
        ),
        // As the generated stub does: forwards to the client, which the tests assert on.
        PaneOpenCommand: vi.fn((client: { rpcCall: (...a: unknown[]) => unknown }, data: unknown, opts: unknown) => client.rpcCall("pane.open", data, opts)),
    };
    const rpcCall = vi.fn(async () => ({}));
    return { state, rpc, rpcCall };
});

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: h.rpc }));
vi.mock("@/app/store/ui-pref", async () => (await import("@/app/store/ui-pref-test-utils")).fakeUiPref());

const tabs = vi.hoisted(() => ({ opened: [] as string[][], closeResult: true, closeError: "" }));
vi.mock("./files-open", async (orig) => ({
    ...(await orig<typeof import("./files-open")>()),
    openFolderInNewTab: async (from: string, dir: string) => {
        tabs.opened.push([from, dir]);
    },
    closeOwnTab: async () => {
        if (tabs.closeError) throw new Error(tabs.closeError);
        return tabs.closeResult;
    },
}));
const blocks = vi.hoisted(() => new Map<string, { meta: Record<string, unknown> }>());
vi.mock("@/app/store/mos", async (orig) => ({
    ...(await orig<typeof import("@/app/store/mos")>()),
    getObjectValue: (oref: string | null) => (oref ? blocks.get(oref.replace(/^block:/, "")) : undefined),
}));
const media = vi.hoisted(() => ({
    // Typed with the real signatures, so `mock.calls` carries the arguments.
    range: vi.fn<typeof import("@/app/element/local-media").fetchMediaRange>(async () => ({
        blob: new Blob(["fn main() {}\n"]),
        total: 13,
    })),
    blob: vi.fn<typeof import("@/app/element/local-media").fetchMediaBlob>(async () => new Blob(["png"], { type: "image/png" })),
}));
vi.mock("@/app/element/local-media", async (orig) => ({
    ...(await orig<typeof import("@/app/element/local-media")>()),
    fetchMediaRange: media.range,
    fetchMediaBlob: media.blob,
}));
// The system's own icons (files-icons.ts): the fake makes whatever `icons.url` says, or none.
const icons = vi.hoisted(() => ({ url: null as string | null, asked: [] as string[], settings: {} as Record<string, unknown> }));
vi.mock("./files-icons", async (orig) => ({
    ...(await orig<typeof import("./files-icons")>()),
    systemIcon: async (t: { kind: string; ext: string }, px: number) => {
        icons.asked.push(`${t.kind}:${t.ext}:${px}`);
        return icons.url;
    },
}));
vi.mock("@/app/store/block-atom-cache", async (orig) => ({
    ...(await orig<typeof import("@/app/store/block-atom-cache")>()),
    getSettingsKeyAtom: (key: string) => () => icons.settings[key],
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: { rpcCall: h.rpcCall } }));
vi.mock("@/app/store/mps", () => {
    const mock = {
        muxEventSubscribe: (sub: { eventType: string; handler: (e: unknown) => void }) => {
            h.state.handlers.push(sub.handler);
            h.state.byType.set(sub.eventType, [...(h.state.byType.get(sub.eventType) ?? []), sub.handler]);
            return () => {};
        },
    };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        mock.muxEventSubscribe({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); } } as any);
    return { ...mock, onMuxEvent };
});

import { getPaneTab } from "@/app/store/pane-tab-registry";
import { runCommand } from "@/app/keybindings/app-api";
import { onSrvInfo } from "@/app/store/srv-info";
import { setPlatform } from "@/util/platformutil";
import { NO_HOST_CAPS } from "@/util/host-caps";
import { FilesModel } from "./files-model";
import { openTargetOf, runsWhenOpenedByOs } from "./files-open";
import { clipboard, setClipboard } from "./files-ops";
import { buildRowMenu } from "./files-menus";
import { recentPlaces, resetPlacesForTests } from "./files-pins";
import { resetThumbnailsForTests } from "./files-thumbs";
import { noteToolCall, noteToolResult, resetTouchedForTests } from "@/app/store/touched-files";
import { beginPathDrag, endPathDrag, installFileDropController, PATHS_MIME } from "@/app/drag/file-drop";
import { errorMessage, FilesView, formatModified } from "./files-view";
import { filesPaneTab, filesTitle } from "./files";
import { isPlanProblem, planDestination } from "@/app/deeplinks/destination-meta";
import { parseLink } from "@/app/deeplinks/parse";
import { focusHeldPlace } from "@/util/link-focus";

const f = (name: string, over: Partial<FsEntry> = {}): FsEntry => ({
    name,
    is_dir: false,
    is_symlink: false,
    hidden: false,
    readonly: false,
    size: 10,
    mtime: 0,
    ...over,
});
const d = (name: string, over: Partial<FsEntry> = {}): FsEntry => f(name, { is_dir: true, size: undefined, ...over });

const HOME = "C:\\Users\\a";

/** `frameContextMenu` stands in for the pane frame, which listens above the view
 *  with a Solid handler (so it takes part in Solid's delegated bubbling). */
function mount(meta: Record<string, unknown> = {}, frameContextMenu?: (e: MouseEvent) => void, backdrop?: ResolvedBackdrop) {
    const [m, setM] = createSignal<Record<string, unknown>>(meta);
    const [visibility, setVisibility] = createSignal<"active" | "dormant" | "windowHidden">("active");
    const ctx: PaneTabHostContext = {
        blockId: "b1",
        meta: () => m() as MetaType,
        setMeta: async (patch) => {
            const next = { ...m() };
            for (const [k, v] of Object.entries(patch)) {
                if (v === null) delete next[k];
                else next[k] = v;
            }
            setM(next);
        },
        isFocused: () => true,
        visibility,
    };
    const model = new FilesModel(ctx);
    const r = render(() => (
        <PaneBackdropContext.Provider value={() => backdrop}>
            <div onContextMenu={frameContextMenu}>
                <FilesView model={model} ctx={ctx} />
            </div>
        </PaneBackdropContext.Provider>
    ));
    const names = () => [...r.container.querySelectorAll(".files-rows .files-name")].map((n) => n.textContent);
    const list = () => r.container.querySelector(".files-list") as HTMLElement;
    const row = (name: string) =>
        [...r.container.querySelectorAll(".files-rows .files-row")].find((x) => x.querySelector(".files-name")?.textContent === name) as HTMLElement;
    return { ...r, model, ctx, meta: m, setVisibility, names, list, row };
}

beforeEach(() => {
    setPlatform("win32");
    h.state.dirs.clear();
    h.state.errors.clear();
    h.state.pageSize = 0;
    h.state.handlers = [];
    h.state.byType = new Map();
    setClipboard(null);
    resetPlacesForTests();
    icons.url = null;
    icons.asked = [];
    icons.settings = {};
    h.state.dirs.set(HOME, [f("b.txt"), d("src"), f(".env", { hidden: true }), f("a10.md"), f("a2.md")]);
    h.state.dirs.set(`${HOME}\\src`, [f("main.rs")]);
    for (const fn of Object.values(h.rpc)) fn.mockClear();
    h.rpcCall.mockClear();
    // ResizeObserver isn't in jsdom.
    (globalThis as { ResizeObserver?: unknown }).ResizeObserver ??= class {
        observe() {}
        unobserve() {}
        disconnect() {}
    };
});

afterEach(() => {
    cleanup();
    setPlatform("darwin");
});

describe("the Files pane: listing", () => {
    it("opens Home, folders first, names sorted naturally, hidden files hidden", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["src", "a2.md", "a10.md", "b.txt"]));
        expect(v.meta()["files:path"]).toBe(HOME);
        expect(h.rpc.FsWatchCommand).toHaveBeenCalledWith(expect.anything(), { path: HOME, block_id: "b1" });
        expect(v.container.querySelector(".files-status")?.textContent).toBe("4 items");
    });

    it("shows hidden files when asked, and remembers it in the block", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.container.querySelector('[aria-label="Show hidden files"]')!);
        await waitFor(() => expect(v.names()).toContain(".env"));
        expect(v.meta()["files:hidden"]).toBe(true);
    });

    it("sorts by a column, and the other way on a second click", async () => {
        h.state.dirs.set(HOME, [f("small", { size: 1 }), f("big", { size: 9 }), f("mid", { size: 5 })]);
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["big", "mid", "small"]));
        const size = [...v.container.querySelectorAll(".files-header .files-cell")].find((c) => c.textContent?.startsWith("Size"))!;
        fireEvent.click(size);
        await waitFor(() => expect(v.names()).toEqual(["small", "mid", "big"]));
        fireEvent.click(size);
        await waitFor(() => expect(v.names()).toEqual(["big", "mid", "small"]));
        expect(v.meta()["files:sortdir"]).toBe("desc");
    });

    it("paints the first page, then the rest", async () => {
        h.state.pageSize = 2;
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        expect(h.rpc.FsListCommand.mock.calls.filter((c) => (c[1] as { path: string }).path === HOME).length).toBe(3);
    });

    it("says why a folder can't be listed, never shows it as empty", async () => {
        h.state.errors.set(HOME, { kind: "permission_denied", message: "Access is denied." });
        const v = mount();
        await waitFor(() => expect(v.container.querySelector(".files-notice-error")?.textContent).toContain("You don't have permission"));
        expect(v.container.textContent).not.toContain("This folder is empty");
        h.state.errors.clear();
        fireEvent.click(v.getByText("Try again"));
        await waitFor(() => expect(v.names()).toHaveLength(4));
    });

    it("explains a macOS denial with where to turn access on", () => {
        expect(errorMessage("os_blocked", "Operation not permitted", "Documents")).toBe(
            "macOS blocked AgentMux from reading Documents. Open System Settings → Privacy & Security → Files & Folders, turn AgentMux on, then try again."
        );
    });
});

// SPEC_FILES_ZOOM_2026_10_08.md: the shared per-pane zoom (`term:zoom`).
// Places zooms apart from the rest (SPEC_EDITOR_TREE_AND_EDITOR_SEPARATE_ZOOM_2026_11_16.md §9): the root is
// not zoomed, its parts are.
describe("the Files pane: zoom", () => {
    const mains = (v: ReturnType<typeof mount>) => [...v.container.querySelectorAll<HTMLElement>('.files-zoom[data-zoom-part="main"]')];
    const places = (v: ReturnType<typeof mount>) => v.container.querySelector<HTMLElement>('.files-zoom[data-zoom-part="places"]');
    const levels = (v: ReturnType<typeof mount>) => mains(v).map((m) => m.style.zoom);

    // The control bar at the top and the footer are the chrome's (the title bar's, the menus'), not the pane's.
    const CHROME = "var(--zoomfactor)";

    it("zooms the list with the pane's term:zoom, and is 1 when unset; the toolbar and the footer follow the chrome's; the root is never zoomed", async () => {
        const v = mount();
        const root = v.container.querySelector(".files-view") as HTMLElement;
        expect(mains(v)).toHaveLength(3);
        expect(levels(v)).toEqual([CHROME, "1", CHROME]);
        expect(root.style.zoom).toBe("");
        await v.ctx.setMeta({ "term:zoom": 1.5 });
        expect(levels(v)).toEqual([CHROME, "1.5", CHROME]);
        await v.ctx.setMeta({ "term:zoom": null });
        expect(levels(v)).toEqual([CHROME, "1", CHROME]);
        expect(root.style.zoom).toBe("");
    });

    it("marks the toolbar and the footer as drawn at the chrome's zoom (a Ctrl+wheel over them steps the chrome), and the list and Places as the pane's", () => {
        const v = mount();
        const scopes = [...v.container.querySelectorAll<HTMLElement>(".files-zoom")].map((el) => el.getAttribute("data-zoom-scope"));
        expect([scopes[0], scopes[scopes.length - 1]]).toEqual(["chrome", "chrome"]);
        expect(scopes.slice(1, -1).every((s) => s === "pane")).toBe(true);
    });

    it("zooms Places on its own level, and never moves the rest with it", async () => {
        const v = mount({ "term:zoom": 1.5, "files:places_zoom": 1.2 });
        expect(places(v)!.style.zoom).toBe("1.2");
        expect(levels(v)).toEqual([CHROME, "1.5", CHROME]);
        await v.ctx.setMeta({ "files:places_zoom": 2 });
        expect(places(v)!.style.zoom).toBe("2");
        expect(levels(v)).toEqual([CHROME, "1.5", CHROME]);
        await v.ctx.setMeta({ "term:zoom": 1 });
        expect(places(v)!.style.zoom).toBe("2");
    });

    it("gives Places the size the pane had on its first start, once", async () => {
        const v = mount({ "term:zoom": 1.3 });
        await waitFor(() => expect(v.meta()["files:places_zoom"]).toBe(1.3));
        expect(places(v)!.style.zoom).toBe("1.3");
        await v.ctx.setMeta({ "term:zoom": 1.6 });
        expect(places(v)!.style.zoom).toBe("1.3");
    });

    it("keeps the keyboard in Places when the pane takes focus after a click there, so the zoom keys stay on Places", async () => {
        const v = mount();
        const p = places(v)!;
        expect(p.getAttribute("tabindex")).toBe("-1");
        p.focus();
        v.model.focusList!();
        expect(document.activeElement).toBe(p);
        // From anywhere else the pane still hands focus to the list.
        (document.activeElement as HTMLElement).blur();
        v.model.focusList!();
        expect(document.activeElement).toBe(v.list());
    });

    it("draws no Places part when the sidebar is hidden, so no part is named that is not there", () => {
        const v = mount({ "files:sidebar": false });
        expect(places(v)).toBeNull();
        expect(mains(v)).toHaveLength(3);
    });
});

describe("the Files pane: system icons", () => {
    const glyphs = (v: ReturnType<typeof mount>) => v.container.querySelectorAll(".files-rows .files-row i.fa.files-icon, .files-rows .files-row i.fa-folder");
    const pictures = (v: ReturnType<typeof mount>) => [...v.container.querySelectorAll<HTMLImageElement>(".files-rows .files-row img.files-sys-icon")];

    it("keeps the built-in glyph, in the same 16 px box, while there is no system icon", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toContain("b.txt"));
        expect(pictures(v)).toHaveLength(0);
        const boxes = [...v.container.querySelectorAll(".files-rows .files-row .files-icon-box")];
        expect(boxes).toHaveLength(4);
        for (const box of boxes) expect(box.querySelector("i.fa")).not.toBeNull();
    });

    it("shows the system's picture for each entry in the same box, asking by file type and size, never by path", async () => {
        icons.url = "blob:sys-icon";
        const v = mount();
        await waitFor(() => expect(pictures(v)).toHaveLength(4));
        expect(glyphs(v)).toHaveLength(0);
        for (const img of pictures(v)) {
            expect(img.parentElement?.className).toContain("files-icon-box");
            expect([img.width, img.height]).toEqual([16, 16]);
            expect(img.getAttribute("src")).toBe("blob:sys-icon");
        }
        expect([...new Set(icons.asked)].sort()).toEqual(["dir::16", "file:md:16", "file:txt:16"]);
    });

    it("asks for a bigger picture when the pane is zoomed, so it stays sharp", async () => {
        icons.url = "blob:sys-icon";
        const v = mount({ "term:zoom": 1.5 });
        await waitFor(() => expect(pictures(v)).toHaveLength(4));
        expect(new Set(icons.asked.map((a) => a.split(":")[2]))).toEqual(new Set(["24"]));
    });

    it("keeps the glyphs and asks for nothing when the setting is app", async () => {
        icons.url = "blob:sys-icon";
        icons.settings["files:icons"] = "app";
        const v = mount();
        await waitFor(() => expect(v.names()).toContain("b.txt"));
        expect(icons.asked).toEqual([]);
        expect(pictures(v)).toHaveLength(0);
        expect(v.container.querySelectorAll(".files-rows .files-row .files-icon-box i.fa")).toHaveLength(4);
    });
});

describe("the Files pane: navigation", () => {
    it("opens a folder on double-click, and goes back, forward and up", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.dblClick(v.row("src"));
        await waitFor(() => expect(v.names()).toEqual(["main.rs"]));
        expect(v.meta()["files:path"]).toBe(`${HOME}\\src`);
        // Tooling reads the folder shown here (verify-shortcuts.mjs's temp-tree guard).
        const root = v.container.querySelector(".files-view");
        expect(root?.getAttribute("data-path")).toBe(`${HOME}\\src`);
        expect(root?.getAttribute("data-connection") ?? "").toBe("");
        fireEvent.keyDown(v.list(), { key: "ArrowLeft", altKey: true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.keyDown(v.list(), { key: "ArrowRight", altKey: true });
        await waitFor(() => expect(v.names()).toEqual(["main.rs"]));
        fireEvent.keyDown(v.list(), { key: "ArrowUp", altKey: true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        // Up lands on the folder it came out of.
        await waitFor(() => expect(v.model.selection().focus).toBe("src"));
    });

    it("leaves a key the table gives a global command to the dispatcher (Masty's macOS L3)", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("a10.md"));
        const before = v.model.selection().focus;
        // Ctrl+Shift+↑ is pane:focus:up: not swallowed as a list move.
        expect(fireEvent.keyDown(v.list(), { key: "ArrowUp", ctrlKey: true, shiftKey: true })).toBe(true);
        expect(v.model.selection().focus).toBe(before);
        // A plain ↑ is still the list's.
        expect(fireEvent.keyDown(v.list(), { key: "ArrowUp" })).toBe(false);
        expect(v.model.selection().focus).not.toBe(before);
    });

    it("goes back, forward and up through the App API's RunCommand too", async () => {
        const errors: unknown[] = [];
        const onError = (e: ErrorEvent) => errors.push(e.error);
        window.addEventListener("error", onError);
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.dblClick(v.row("src"));
        await waitFor(() => expect(v.names()).toEqual(["main.rs"]));
        fireEvent.click(v.row("main.rs"));
        const deps = { platform: "other" as const, focusedBlockId: () => "b1", focusBlock: () => true, runGlobal: () => false };
        expect(runCommand("files:back", "b1", deps)).toEqual({ ran: true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        expect(runCommand("files:forward", "b1", deps)).toEqual({ ran: true });
        await waitFor(() => expect(v.names()).toEqual(["main.rs"]));
        expect(runCommand("files:up", "b1", deps)).toEqual({ ran: true });
        await waitFor(() => expect(v.model.selection().focus).toBe("src"));
        window.removeEventListener("error", onError);
        expect(errors).toEqual([]);
    });

    it("opens a file by its kind, beside the pane", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.dblClick(v.row("b.txt"));
        // After looking for an Editor on screen to add the file to (none here).
        await waitFor(() =>
            expect(h.rpcCall).toHaveBeenCalledWith(
                "pane.open",
                { view: "editor", file: `${HOME}\\b.txt`, split_direction: "right", split_reference_block_id: "b1" },
                {}
            )
        );
        // The Editor shows images, video, PDFs and other binaries itself.
        expect(openTargetOf("a.png")).toBe("editor");
        expect(openTargetOf("a.pdf")).toBe("editor");
        expect(openTargetOf("a.zip")).toBe("editor");
        expect(openTargetOf("a.docx")).toBe("os");
        expect(openTargetOf("setup.exe")).toBe("program");
        expect(openTargetOf("Makefile")).toBe("editor");
    });

    it("asks before running a program", async () => {
        h.state.dirs.set(HOME, [f("setup.exe")]);
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["setup.exe"]));
        fireEvent.dblClick(v.row("setup.exe"));
        expect(h.rpc.FsOpenCommand).not.toHaveBeenCalled();
        fireEvent.click(screen.getByText("Run"));
        expect(h.rpc.FsOpenCommand).toHaveBeenCalledWith(expect.anything(), { path: `${HOME}\\setup.exe`, block_id: "b1", run_confirmed: true });
    });

    it("knows what each system runs when it opens a file with its default app, and still opens scripts in the Editor", async () => {
        expect(runsWhenOpenedByOs("setup.exe")).toBe(true);
        expect(runsWhenOpenedByOs("notes.docx")).toBe(false);
        // The tests run as Windows.
        for (const name of ["a.bat", "a.CMD", "a.vbs", "a.js", "a.hta", "a.jar", "a.wsf", "a.msc"]) expect(runsWhenOpenedByOs(name), name).toBe(true);
        expect(runsWhenOpenedByOs("a.command")).toBe(false);
        setPlatform("darwin");
        for (const name of ["a.command", "a.tool", "a.terminal", "a.jar", "a.app"]) expect(runsWhenOpenedByOs(name), name).toBe(true);
        for (const name of ["a.js", "a.bat", "a.desktop"]) expect(runsWhenOpenedByOs(name), name).toBe(false);
        setPlatform("linux");
        for (const name of ["a.desktop", "a.AppImage", "a.jar"]) expect(runsWhenOpenedByOs(name), name).toBe(true);
        for (const name of ["a.js", "a.command", "a.bat"]) expect(runsWhenOpenedByOs(name), name).toBe(false);
        setPlatform("win32");
        // A double-click on source still opens it in the Editor.
        expect(openTargetOf("build.bat")).toBe("editor");
        expect(openTargetOf("app.js")).toBe("editor");
    });

    const chooseFromMenu = async (v: ReturnType<typeof mount>, name: string, label: string) => {
        fireEvent.contextMenu(v.row(name));
        const item = [...document.body.querySelectorAll(".ctx-menu .ctx-menu-item")].find((row) => row.querySelector(".ctx-menu-label")?.textContent === label);
        fireEvent.click(item!);
    };

    it("asks before the menu's Open with default app runs a script, and not for a document", async () => {
        h.state.dirs.set(HOME, [f("build.bat"), f("notes.docx")]);
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["build.bat", "notes.docx"]));
        await chooseFromMenu(v, "build.bat", "Open with default app");
        expect(h.rpc.FsOpenCommand).not.toHaveBeenCalled();
        fireEvent.click(screen.getByText("Run"));
        expect(h.rpc.FsOpenCommand).toHaveBeenCalledWith(expect.anything(), { path: `${HOME}\\build.bat`, block_id: "b1", run_confirmed: true });
        h.rpc.FsOpenCommand.mockClear();
        fireEvent.keyDown(document.body, { key: "Escape" });
        await chooseFromMenu(v, "notes.docx", "Open with default app");
        expect(h.rpc.FsOpenCommand).toHaveBeenCalledWith(expect.anything(), { path: `${HOME}\\notes.docx`, block_id: "b1" });
    });

    it("asks first, naming the agent, for a file srv says a container agent can write, and opens it once confirmed", async () => {
        h.state.dirs.set(HOME, [f("notes.docx")]);
        h.rpc.FsOpenCommand.mockRejectedValueOnce(new Error("[asks-first:aria] This file is in the folder of aria, a container agent that can change it."));
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["notes.docx"]));
        await chooseFromMenu(v, "notes.docx", "Open with default app");
        await waitFor(() => expect(screen.getByText("Open notes.docx?")).toBeTruthy());
        expect(document.body.textContent).toContain("the folder of aria, a container agent that can change it");
        fireEvent.click(screen.getByText("Open"));
        expect(h.rpc.FsOpenCommand).toHaveBeenLastCalledWith(expect.anything(), { path: `${HOME}\\notes.docx`, block_id: "b1", confirmed: true });
    });

    it("asks to run a file srv says the system would run, and opens it once confirmed", async () => {
        h.state.dirs.set(HOME, [f("notes.docx")]);
        h.rpc.FsOpenCommand.mockRejectedValueOnce(new Error("[asks-first-run] Opening this file with your computer's app runs it."));
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["notes.docx"]));
        await chooseFromMenu(v, "notes.docx", "Open with default app");
        await waitFor(() => expect(screen.getByText("Run")).toBeTruthy());
        fireEvent.click(screen.getByText("Run"));
        expect(h.rpc.FsOpenCommand).toHaveBeenLastCalledWith(expect.anything(), { path: `${HOME}\\notes.docx`, block_id: "b1", run_confirmed: true });
    });

    it("shows any other failure to open as a status, not a question", async () => {
        h.state.dirs.set(HOME, [f("notes.docx")]);
        h.rpc.FsOpenCommand.mockRejectedValueOnce(new Error("no app for this file"));
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["notes.docx"]));
        await chooseFromMenu(v, "notes.docx", "Open with default app");
        await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toContain("no app for this file"));
        expect(screen.queryByText("Open notes.docx?")).toBeNull();
    });

    it("shows each agent's name in its pane colour, at the theme's text lightness", async () => {
        const v = mount();
        await waitFor(() => expect(v.getByText("korp")).toBeTruthy());
        // A stored ui:color wins; an agent with none gets the deterministic
        // pick its pane would be seeded with. The name takes that hue at the lightness made for
        // text on the theme's surface (readableAgentColor), not the raw colour (#22c55e, which the palette reads as Jade).
        expect((v.getByText("korp") as HTMLElement).style.color).toBe("rgb(57, 203, 142)");
        const loap = (v.getByText("loap") as HTMLElement).style.color;
        expect(loap).not.toBe("");
        expect(loap).not.toBe("rgb(57, 203, 142)");
    });

    it("opens only the Files pane's menu on blank space, not the pane frame's as well", async () => {
        // The pane frame listens above the view; a right-click that reaches it
        // opens the generic pane menu on top of the Files pane's own.
        const reachedFrame = vi.fn();
        const v = mount({}, reachedFrame);
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.contextMenu(v.list());
        expect(document.body.querySelector(".ctx-menu")).toBeTruthy();
        expect(reachedFrame).not.toHaveBeenCalled();
        // Rows already behaved this way.
        fireEvent.keyDown(document.body, { key: "Escape" });
        fireEvent.contextMenu(v.row("src"));
        expect(reachedFrame).not.toHaveBeenCalled();
    });

    it("lists each agent's folder under Places", async () => {
        const v = mount();
        await waitFor(() => expect(v.getByText("korp")).toBeTruthy());
        fireEvent.click(v.getByText("korp"));
        await waitFor(() => expect(v.meta()["files:path"]).toBe(`${HOME}\\.agentmux\\agents\\korp`));
    });
});

describe("the Files pane: what a copy or a cut says", () => {
    it("says to copy or move it for one entry, them for several", async () => {
        const v = mount();
        await waitFor(() => expect(v.model.rawEntries().length).toBeGreaterThan(1));
        const entries = v.model.rawEntries();
        v.model.copyToClipboard("copy", entries);
        expect(v.model.status()?.text).toBe(`Copied ${entries.length} items: paste to copy them`);
        v.model.copyToClipboard("cut", entries);
        expect(v.model.status()?.text).toBe(`Cut ${entries.length} items: paste to move them`);
        v.model.copyToClipboard("copy", entries.slice(0, 1));
        expect(v.model.status()?.text).toBe(`Copied ${entries[0].name}: paste to copy it`);
        v.model.copyToClipboard("cut", entries.slice(0, 1));
        expect(v.model.status()?.text).toBe(`Cut ${entries[0].name}: paste to move it`);
        // The class files.scss wraps in a narrow pane (files-status.layout.test.ts).
        await waitFor(() => expect(v.container.querySelector(".files-status-message")?.textContent).toBe(v.model.status()?.text));
    });
});

describe("the Files pane: keyboard and selection", () => {
    it("moves with the arrows, extends with Shift, selects all, and jumps by typing", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.keyDown(v.list(), { key: "ArrowDown" });
        expect([...v.model.selection().names]).toEqual(["src"]);
        fireEvent.keyDown(v.list(), { key: "ArrowDown", shiftKey: true });
        expect([...v.model.selection().names]).toEqual(["src", "a2.md"]);
        expect(v.container.querySelector(".files-status")?.textContent).toContain("2 selected");
        fireEvent.keyDown(v.list(), { key: "a", ctrlKey: true });
        expect(v.model.selection().names.size).toBe(4);
        fireEvent.keyDown(v.list(), { key: "b" });
        expect([...v.model.selection().names]).toEqual(["b.txt"]);
    });

    it("selects with clicks: plain, Ctrl and Shift", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("a2.md"));
        fireEvent.click(v.row("b.txt"), { shiftKey: true });
        expect([...v.model.selection().names]).toEqual(["a2.md", "a10.md", "b.txt"]);
        fireEvent.click(v.row("a10.md"), { ctrlKey: true });
        expect([...v.model.selection().names]).toEqual(["a2.md", "b.txt"]);
    });
});

describe("the Files pane on an SSH host (remote terminals spec §6.3)", () => {
    const HOST_HOME = "/home/u";
    const on = { connection: "user@box", block_id: "b1" };
    beforeEach(() => {
        h.state.dirs.set(HOST_HOME, [f("notes.md"), d("proj")]);
    });

    it("lists the host's folder through srv, unwatched, with no git, and says where it is", async () => {
        const v = mount({ connection: "user@box", "files:path": HOST_HOME });
        await waitFor(() => expect(v.names()).toEqual(["proj", "notes.md"]));
        expect(h.rpc.FsListCommand).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ path: HOST_HOME, ...on }), expect.anything());
        expect(h.rpc.FsWatchCommand).not.toHaveBeenCalled();
        expect(h.rpc.FsGitStatusCommand).not.toHaveBeenCalled();
        expect(v.container.querySelector(".files-crumb-host")?.textContent).toContain("user@box");
        expect(v.container.querySelector(".files-view")?.getAttribute("data-connection")).toBe("user@box");
        // The host is listed under Remote, and marked as the one shown.
        await waitFor(() => expect(v.container.querySelector(".files-place-active")?.textContent).toContain("user@box"));
        expect(v.container.textContent).not.toContain("wsl://Ubuntu");
    });

    it("a Remote place opens the host's home; a local place comes back to this computer", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        h.state.dirs.set("~", [f("notes.md"), d("proj")]);
        const host = await waitFor(() => {
            const b = [...v.container.querySelectorAll(".files-place")].find((x) => x.textContent?.includes("user@box"));
            if (!b) throw new Error("no Remote place yet");
            return b;
        });
        fireEvent.click(host);
        await waitFor(() => expect(v.names()).toEqual(["proj", "notes.md"]));
        expect(v.meta().connection).toBe("user@box");
        expect(h.rpc.FsListCommand).toHaveBeenLastCalledWith(expect.anything(), expect.objectContaining({ path: "~", ...on }), expect.anything());
        // Back: nothing from the host's history.
        expect(v.model.canBack()).toBe(false);
        const home = [...v.container.querySelectorAll(".files-place")].find((b) => b.textContent?.includes("Home"))!;
        fireEvent.click(home);
        await waitFor(() => expect(v.names()).toHaveLength(4));
        expect(v.meta().connection).toBeUndefined();
        expect(h.rpc.FsListCommand).toHaveBeenLastCalledWith(expect.anything(), { path: HOME, cursor: undefined, limit: 1000 }, undefined);
        // On one connection, a Places click is history like any navigation.
        const docs = [...v.container.querySelectorAll(".files-place")].find((b) => b.textContent?.includes("Documents"))!;
        h.state.dirs.set(`${HOME}\\Documents`, [f("x.txt")]);
        fireEvent.click(docs);
        await waitFor(() => expect(v.names()).toEqual(["x.txt"]));
        expect(v.model.canBack()).toBe(true);
    });

    it("deletes on the host, but has no Trash and no undo of a new item", async () => {
        const v = mount({ connection: "user@box", "files:path": HOST_HOME });
        await waitFor(() => expect(v.names()).toHaveLength(2));
        fireEvent.click(v.row("notes.md"));
        fireEvent.keyDown(v.list(), { key: "Delete" });
        await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toContain("user@box has no Trash"));
        expect(h.rpc.FsTrashCommand).not.toHaveBeenCalled();
        fireEvent.keyDown(v.list(), { key: "Delete", shiftKey: true });
        fireEvent.click(screen.getByText("Delete permanently"));
        await waitFor(() => expect(h.rpc.FsDeleteCommand).toHaveBeenCalledWith(expect.anything(), { paths: [`${HOST_HOME}/notes.md`], ...on }));

        await v.model.createNew("dir");
        expect(h.rpc.FsCreateCommand).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ parent: HOST_HOME, ...on }));
        await v.model.undo();
        expect(h.rpc.FsTrashCommand).not.toHaveBeenCalled();
        expect(v.container.querySelector(".files-status")?.textContent).toContain("has no Trash");
    });

    it("refuses what would hand the host's paths to this computer", async () => {
        const v = mount({ connection: "user@box", "files:path": HOST_HOME });
        await waitFor(() => expect(v.names()).toHaveLength(2));
        // A text file opens in an editor on the host.
        fireEvent.dblClick(v.row("notes.md"));
        await waitFor(() =>
            expect(h.rpcCall).toHaveBeenCalledWith(
                "pane.open",
                expect.objectContaining({ view: "editor", file: `${HOST_HOME}/notes.md`, connection: "user@box" }),
                {}
            )
        );
        // A drop onto a host pane is a copy, even from a local Files pane
        // whose root (`/`) looks like the host's: never a move that deletes
        // the original here.
        expect(v.model.dropKind(["/tmp/notes.md"], true)).toBe("copy");
        // A local clipboard pasted onto the host is an upload: the sources on
        // this computer, the destination on the host.
        setClipboard({ kind: "copy", paths: [`${HOME}\\b.txt`] });
        await v.model.paste();
        expect(h.rpc.FsOpStartCommand).toHaveBeenCalledWith(
            expect.anything(),
            { kind: "copy", sources: [`${HOME}\\b.txt`], dest_dir: HOST_HOME, block_id: "b1", connection: "user@box" },
            { timeout: 180_000 }
        );
        // No preview (it reads through this computer's media stream).
        void v.ctx.setMeta({ "files:preview": true });
        expect(v.model.showPreview()).toBe(false);
        // Nothing is dragged out.
        const drag = new Event("dragstart", { bubbles: true, cancelable: true });
        Object.defineProperty(drag, "dataTransfer", { value: { setData: vi.fn(), effectAllowed: "" } });
        v.row("notes.md").dispatchEvent(drag);
        expect(drag.defaultPrevented).toBe(true);
    });
});

describe("the Files pane: operations", () => {
    it("Delete moves the selection to the Trash, and Undo restores it", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("b.txt"));
        fireEvent.keyDown(v.list(), { key: "Delete" });
        await waitFor(() => expect(h.rpc.FsTrashCommand).toHaveBeenCalledWith(expect.anything(), { paths: [`${HOME}\\b.txt`], block_id: "b1" }));
        await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toContain("Moved b.txt to Trash"));
        fireEvent.click(v.getByText("Undo"));
        await waitFor(() => expect(h.rpc.FsRestoreCommand).toHaveBeenCalledWith(expect.anything(), { paths: [`${HOME}\\b.txt`], block_id: "b1" }));
    });

    it("Shift+Delete asks, naming the item, before deleting for good", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("src"));
        fireEvent.keyDown(v.list(), { key: "Delete", shiftKey: true });
        expect(screen.getByText('Delete "src" permanently?')).toBeTruthy();
        expect(v.container.ownerDocument.body.textContent).toContain("Folders are deleted with everything in them.");
        expect(h.rpc.FsDeleteCommand).not.toHaveBeenCalled();
        fireEvent.click(screen.getByText("Delete permanently"));
        await waitFor(() => expect(h.rpc.FsDeleteCommand).toHaveBeenCalledWith(expect.anything(), { paths: [`${HOME}\\src`] }));
    });

    it("F2 renames in place, checking the name first", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("b.txt"));
        fireEvent.keyDown(v.list(), { key: "F2" });
        const input = v.container.querySelector(".files-rename-input") as HTMLInputElement;
        expect(input).not.toBeNull();
        // The stem is selected, not the extension.
        expect([input.selectionStart, input.selectionEnd]).toEqual([0, 1]);
        input.value = "CON";
        fireEvent.keyDown(input, { key: "Enter" });
        expect(v.container.querySelector(".files-rename-problem")?.textContent).toBe('"CON" is reserved by Windows.');
        expect(h.rpc.FsRenameCommand).not.toHaveBeenCalled();
        input.value = "c.txt";
        fireEvent.keyDown(input, { key: "Enter" });
        await waitFor(() => expect(h.rpc.FsRenameCommand).toHaveBeenCalledWith(expect.anything(), { path: `${HOME}\\b.txt`, new_name: "c.txt" }));
    });

    it("New folder picks a free name and starts renaming it", async () => {
        h.state.dirs.set(HOME, [d("New folder")]);
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["New folder"]));
        fireEvent.click(v.container.querySelector('[aria-label="New folder"]')!);
        await waitFor(() =>
            expect(h.rpc.FsCreateCommand).toHaveBeenCalledWith(expect.anything(), { parent: HOME, name: "New folder (2)", kind: "dir" })
        );
    });
});

describe("the Files pane: rows (muxreview on #4201)", () => {
    it("keeps each row's element across a scroll and a re-list", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        const before = v.row("b.txt");
        fireEvent.scroll(v.list(), { target: { scrollTop: 5 } });
        expect(v.row("b.txt")).toBe(before);
        h.state.dirs.set(HOME, [f("b.txt"), d("src"), f("a2.md"), f("a10.md"), f("z.txt")]);
        h.state.handlers.forEach((fn) => fn({ data: { dir: HOME } }));
        await waitFor(() => expect(v.names()).toContain("z.txt"));
        expect(v.row("b.txt")).toBe(before);
    });

    it("commits a rename once: the blur after Enter doesn't repeat it", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("b.txt"));
        fireEvent.keyDown(v.list(), { key: "F2" });
        const input = v.container.querySelector(".files-rename-input") as HTMLInputElement;
        input.value = "c.txt";
        fireEvent.keyDown(input, { key: "Enter" });
        fireEvent.blur(input);
        await waitFor(() => expect(h.rpc.FsRenameCommand).toHaveBeenCalledTimes(1));
        await new Promise((r) => setTimeout(r, 20));
        expect(h.rpc.FsRenameCommand).toHaveBeenCalledTimes(1);
    });

    it("Escape cancels: the blur that follows doesn't rename", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("b.txt"));
        fireEvent.keyDown(v.list(), { key: "F2" });
        const input = v.container.querySelector(".files-rename-input") as HTMLInputElement;
        input.value = "c.txt";
        fireEvent.keyDown(input, { key: "Escape" });
        fireEvent.blur(input);
        await new Promise((r) => setTimeout(r, 20));
        expect(h.rpc.FsRenameCommand).not.toHaveBeenCalled();
    });
});

describe("the Files pane: scrolling to a row (muxreview on #4201)", () => {
    const many = () => Array.from({ length: 200 }, (_, i) => f(`file${String(i).padStart(3, "0")}.txt`));

    it("scrolls a new item into view so its rename box mounts", async () => {
        h.state.dirs.set(HOME, many());
        const v = mount();
        await waitFor(() => expect(v.names().length).toBeGreaterThan(0));
        // Lists after the create include the new file, which sorts last.
        h.state.dirs.set(HOME, [...many(), f("New file.txt")]);
        await v.model.createNew("file");
        await waitFor(() => expect(v.container.querySelector(".files-rename-input")).not.toBeNull());
        expect(v.list().scrollTop).toBeGreaterThan(0);
    });

    it("scrolls OpenFiles' selection into view", async () => {
        h.state.dirs.set(HOME, many());
        const v = mount({ "files:path": HOME, "files:select": ["file180.txt"] });
        await waitFor(() => expect(v.model.selection().focus).toBe("file180.txt"));
        await waitFor(() => expect(v.list().scrollTop).toBeGreaterThan(0));
    });
});

describe("the Files pane: deliberate selection (muxreview on #4201)", () => {
    it("Delete does nothing once the selection is cleared, even with a row focused", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("b.txt"));
        fireEvent.click(v.list());
        expect(v.model.selection().names.size).toBe(0);
        fireEvent.keyDown(v.list(), { key: "Delete" });
        fireEvent.keyDown(v.list(), { key: "Delete", shiftKey: true });
        await new Promise((r) => setTimeout(r, 20));
        expect(h.rpc.FsTrashCommand).not.toHaveBeenCalled();
        expect(screen.queryByText(/permanently\?/)).toBeNull();
    });

    it("leaving the rename box with a bad name cancels it, so the keys work again", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("b.txt"));
        fireEvent.keyDown(v.list(), { key: "F2" });
        const input = v.container.querySelector(".files-rename-input") as HTMLInputElement;
        input.value = "a:b";
        // Focus moves elsewhere: a real blur, with the box no longer active.
        v.list().focus();
        await waitFor(() => expect(v.model.renaming()).toBeNull());
        expect(h.rpc.FsRenameCommand).not.toHaveBeenCalled();
        fireEvent.keyDown(v.list(), { key: "ArrowUp" });
        expect(v.model.selection().focus).toBe("a10.md");
    });

    it("keeps renaming when only the window loses focus (Alt+Tab)", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("b.txt"));
        fireEvent.keyDown(v.list(), { key: "F2" });
        const input = v.container.querySelector(".files-rename-input") as HTMLInputElement;
        expect(document.activeElement).toBe(input);
        input.value = "c.txt";
        // A window blur: the event fires, but the box stays the active element.
        fireEvent.blur(input);
        await new Promise((r) => setTimeout(r, 20));
        expect(v.model.renaming()).toBe("b.txt");
        expect(h.rpc.FsRenameCommand).not.toHaveBeenCalled();
    });

    it("watches again after a failed watch", async () => {
        h.rpc.FsWatchCommand.mockRejectedValueOnce(new Error("cap"));
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        await waitFor(() => expect(h.rpc.FsWatchCommand).toHaveBeenCalledTimes(1));
        v.model.refresh();
        await waitFor(() => expect(h.rpc.FsWatchCommand).toHaveBeenCalledTimes(2));
    });
});

describe("the Files pane: preview and filter (Phase 2a)", () => {
    beforeEach(() => {
        media.range.mockClear();
        media.blob.mockClear();
        (URL as unknown as { createObjectURL: unknown }).createObjectURL ??= () => "blob:x";
        (URL as unknown as { revokeObjectURL: unknown }).revokeObjectURL ??= () => {};
    });

    it("Space opens the preview, which shows the selected file's text", async () => {
        h.state.dirs.set(HOME, [f("main.rs", { size: 13 }), f("b.txt")]);
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(2));
        fireEvent.click(v.row("main.rs"));
        fireEvent.keyDown(v.list(), { key: " " });
        expect(v.meta()["files:preview"]).toBe(true);
        await waitFor(() => expect(v.container.querySelector(".files-preview-text")?.textContent).toContain("fn main()"));
        // Read with a range: never the whole file.
        expect(media.range).toHaveBeenCalledWith(`${HOME}\\main.rs`, 0, 256 * 1024 - 1, expect.anything());
    });

    it("says when only the start of a big file is shown", async () => {
        media.range.mockResolvedValueOnce({ blob: new Blob(["x".repeat(10)]), total: 5_000_000 });
        h.state.dirs.set(HOME, [f("big.log", { size: 5_000_000 })]);
        const v = mount({ "files:preview": true });
        await waitFor(() => expect(v.names()).toHaveLength(1));
        fireEvent.click(v.row("big.log"));
        await waitFor(() => expect(v.container.querySelector(".files-preview-more")?.textContent).toContain("Showing the first 256 KB"));
    });

    it("doesn't show a binary file as text", async () => {
        media.range.mockResolvedValueOnce({ blob: new Blob([new Uint8Array([77, 90, 0, 1, 2])]), total: 5 });
        h.state.dirs.set(HOME, [f("tool.dat", { size: 5 })]);
        const v = mount({ "files:preview": true });
        await waitFor(() => expect(v.names()).toHaveLength(1));
        fireEvent.click(v.row("tool.dat"));
        await waitFor(() => expect(v.container.querySelector(".files-preview")?.textContent).toContain("not a text file"));
    });

    it("shows an image, and only reads the selection that settled", async () => {
        h.state.dirs.set(HOME, [f("a.png", { size: 3 }), f("b.png", { size: 3 })]);
        const v = mount({ "files:preview": true });
        await waitFor(() => expect(v.names()).toHaveLength(2));
        fireEvent.click(v.row("a.png"));
        fireEvent.click(v.row("b.png"));
        await waitFor(() => expect(v.container.querySelector(".files-preview-media img")).not.toBeNull());
        expect(media.blob).toHaveBeenCalledTimes(1);
        expect(media.blob.mock.calls[0][0]).toBe(`${HOME}\\b.png`);
    });

    it("Ctrl+Space toggles the focused row's selection", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("b.txt"));
        fireEvent.keyDown(v.list(), { key: " ", ctrlKey: true });
        expect(v.model.selection().names.size).toBe(0);
        expect(v.meta()["files:preview"]).toBeUndefined();
    });

    it("Ctrl+F filters the folder; Escape clears it", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.keyDown(v.list(), { key: "f", ctrlKey: true });
        const input = await waitFor(() => v.container.querySelector(".files-filter-input") as HTMLInputElement);
        fireEvent.input(input, { target: { value: "A" } });
        await waitFor(() => expect(v.names()).toEqual(["a2.md", "a10.md"]));
        expect(v.container.querySelector(".files-status")?.textContent).toBe("2 of 4 items match");
        fireEvent.keyDown(input, { key: "Escape" });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        expect(v.container.querySelector(".files-filter-input")).toBeNull();
    });

    it("Escape on the list clears the filter too, though Escape is also a global row (muxreview on #4636)", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.keyDown(v.list(), { key: "f", ctrlKey: true });
        const input = await waitFor(() => v.container.querySelector(".files-filter-input") as HTMLInputElement);
        fireEvent.input(input, { target: { value: "A" } });
        await waitFor(() => expect(v.names()).toEqual(["a2.md", "a10.md"]));
        // Focus back on the list, filter still applied.
        fireEvent.keyDown(v.list(), { key: "Escape" });
        await waitFor(() => expect(v.names()).toHaveLength(4));
    });

    it("offers to clear a filter that matches nothing, also when its box is hidden, in the list and in columns", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.keyDown(v.list(), { key: "/" });
        const input = v.container.querySelector<HTMLInputElement>(".files-filter-input")!;
        fireEvent.input(input, { target: { value: "zzz" } });
        await waitFor(() => expect(v.names()).toHaveLength(0));
        // A press elsewhere hides the box and keeps the filter applied.
        fireEvent.pointerDown(document.body);
        await waitFor(() => expect(v.container.querySelector(".files-filter-input")).toBeNull());
        expect(v.model.filter()).toBe("zzz");
        v.model.toggleColumns();
        await waitFor(() => expect(v.model.columnsOn()).toBe(true));
        expect(v.container.querySelector(".files-notice p")?.textContent).toBe("Nothing here matches “zzz”.");
        // The columns layer covers the whole list area: it is not drawn under the notice, so the button is what a click reaches.
        expect(v.container.querySelector(".files-columns")).toBeNull();
        fireEvent.click(v.getByText("Clear filter"));
        await waitFor(() => expect(v.model.filter()).toBe(""));
        await waitFor(() => expect(v.container.querySelector(".files-notice")).toBeNull());
    });

    it("takes Enter and Space on a notice button as pressing it, not as opening the selection or the preview", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        v.model.setFilter("zzz");
        await waitFor(() => expect(v.container.querySelector(".files-notice button")).not.toBeNull());
        const button = v.container.querySelector(".files-notice button")!;
        const preview = v.model.showPreview();
        // Not prevented: the browser's own activation of the button (a click) goes ahead.
        expect(fireEvent.keyDown(button, { key: "Enter" })).toBe(true);
        expect(fireEvent.keyDown(button, { key: " " })).toBe(true);
        expect(v.model.showPreview()).toBe(preview);
        // The list's own Space still toggles the preview.
        expect(fireEvent.keyDown(v.list(), { key: " " })).toBe(false);
    });

    it("a new folder clears the filter", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        v.model.setFilter("zzz");
        await waitFor(() => expect(v.names()).toHaveLength(0));
        expect(v.container.querySelector(".files-notice p")?.textContent).toBe("Nothing here matches “zzz”.");
        v.model.setFilter("sr");
        await waitFor(() => expect(v.names()).toEqual(["src"]));
        fireEvent.dblClick(v.row("src"));
        await waitFor(() => expect(v.names()).toEqual(["main.rs"]));
        expect(v.model.filter()).toBe("");
    });
});

describe("the Files pane: copy and move (Phase 2a)", () => {
    const opEvent = (data: Record<string, unknown>) =>
        h.state.byType.get("files:op")?.forEach((fn) => fn({ data: { op_id: "op1", kind: "copy", done_items: 0, total_items: 1, done_bytes: 0, total_bytes: 0, ...data } }));

    it("Ctrl+C then Ctrl+V in another folder copies; Ctrl+X then Ctrl+V moves, once", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("b.txt"));
        fireEvent.keyDown(v.list(), { key: "c", ctrlKey: true });
        expect(clipboard()).toEqual({ kind: "copy", paths: [`${HOME}\\b.txt`] });
        fireEvent.dblClick(v.row("src"));
        await waitFor(() => expect(v.names()).toEqual(["main.rs"]));
        fireEvent.keyDown(v.list(), { key: "v", ctrlKey: true });
        await waitFor(() =>
            expect(h.rpc.FsOpStartCommand.mock.lastCall?.[1]).toEqual({ kind: "copy", sources: [`${HOME}\\b.txt`], dest_dir: `${HOME}\\src`, block_id: "b1" })
        );
        // A copy can be pasted again; a cut moves once and empties the clipboard.
        expect(clipboard()).not.toBeNull();
        fireEvent.click(v.row("main.rs"));
        fireEvent.keyDown(v.list(), { key: "x", ctrlKey: true });
        fireEvent.keyDown(v.list(), { key: "ArrowUp", altKey: true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.keyDown(v.list(), { key: "v", ctrlKey: true });
        await waitFor(() => expect(h.rpc.FsOpStartCommand.mock.lastCall?.[1]).toMatchObject({ kind: "move", dest_dir: HOME }));
        await waitFor(() => expect(clipboard()).toBeNull());
    });

    it("shows progress with Cancel, then what happened", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        setClipboard({ kind: "copy", paths: ["D:\\big.iso"] });
        fireEvent.keyDown(v.list(), { key: "v", ctrlKey: true });
        await waitFor(() => expect(v.container.querySelector(".files-op-text")?.textContent).toBe("Copying big.iso"));
        opEvent({ state: "running", done_bytes: 50, total_bytes: 200 });
        await waitFor(() => expect(v.container.querySelector(".files-op-text")?.textContent).toBe("Copying big.iso · 25%"));
        fireEvent.click(v.getByText("Cancel"));
        expect(h.rpc.FsOpCancelCommand.mock.lastCall?.[1]).toEqual({ op_id: "op1" });
        opEvent({ state: "done", done_items: 1 });
        await waitFor(() => expect(v.container.querySelector(".files-op")).toBeNull());
        expect(v.container.querySelector(".files-status")?.textContent).toBe("Copied big.iso");
    });

    it("asks about a conflict and sends the answer", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        setClipboard({ kind: "copy", paths: ["D:\\b.txt"] });
        fireEvent.keyDown(v.list(), { key: "v", ctrlKey: true });
        await waitFor(() => expect(h.rpc.FsOpStartCommand).toHaveBeenCalled());
        opEvent({
            state: "conflict",
            conflict: { question: 1, source: "D:\\b.txt", dest: `${HOME}\\b.txt`, source_is_dir: false, dest_is_dir: false, source_size: 2048, dest_size: 10 },
        });
        await waitFor(() => expect(screen.getByText("“b.txt” already exists here")).toBeTruthy());
        fireEvent.click(screen.getByLabelText(/Do this for every conflict/));
        fireEvent.click(screen.getByText("Keep both"));
        expect(h.rpc.FsOpResolveCommand.mock.lastCall?.[1]).toEqual({ op_id: "op1", question: 1, choice: "keep_both", apply_to_all: true });
    });

    it("takes one answer for a conflict, so a double click can't answer the next one", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        setClipboard({ kind: "copy", paths: ["D:\\b.txt"] });
        fireEvent.keyDown(v.list(), { key: "v", ctrlKey: true });
        await waitFor(() => expect(h.rpc.FsOpStartCommand).toHaveBeenCalled());
        const clash = (question: number, name: string) =>
            opEvent({ state: "conflict", conflict: { question, source: `D:\\${name}`, dest: `${HOME}\\${name}`, source_is_dir: false, dest_is_dir: false } });
        const before = h.rpc.FsOpResolveCommand.mock.calls.length;
        clash(1, "b.txt");
        await waitFor(() => expect(screen.getByText("“b.txt” already exists here")).toBeTruthy());
        fireEvent.click(screen.getByText("Replace"));
        fireEvent.click(screen.getByText("Replace"));
        expect(h.rpc.FsOpResolveCommand.mock.calls.length).toBe(before + 1);
        clash(2, "c.txt");
        await waitFor(() => expect(screen.getByText("“c.txt” already exists here")).toBeTruthy());
        fireEvent.click(screen.getByText("Replace"));
        expect(h.rpc.FsOpResolveCommand.mock.lastCall?.[1]).toEqual({ op_id: "op1", question: 2, choice: "replace", apply_to_all: false });
    });

    it("a click outside the conflict question doesn't stop the copy", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        setClipboard({ kind: "copy", paths: ["D:\\b.txt"] });
        fireEvent.keyDown(v.list(), { key: "v", ctrlKey: true });
        await waitFor(() => expect(h.rpc.FsOpStartCommand).toHaveBeenCalled());
        opEvent({
            state: "conflict",
            conflict: { source: "D:\\b.txt", dest: `${HOME}\\b.txt`, source_is_dir: false, dest_is_dir: false, source_size: 2048, dest_size: 10 },
        });
        await waitFor(() => expect(screen.getByText("“b.txt” already exists here")).toBeTruthy());
        fireEvent.click(document.querySelector(".modal-backdrop")!);
        expect(screen.queryByText("“b.txt” already exists here")).not.toBeNull();
        expect(h.rpc.FsOpResolveCommand).not.toHaveBeenCalled();
    });

    it("an op that finishes before srv replies leaves no progress bar, and keeps its name (muxreview on #4221)", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        h.rpc.FsOpStartCommand.mockImplementationOnce(async () => {
            opEvent({ state: "running", total_items: 1 });
            opEvent({ state: "done", done_items: 1 });
            return { op_id: "op1" };
        });
        setClipboard({ kind: "copy", paths: ["D:\\tiny.txt"] });
        fireEvent.keyDown(v.list(), { key: "v", ctrlKey: true });
        await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toBe("Copied tiny.txt"));
        await new Promise((r) => setTimeout(r, 20));
        expect(v.container.querySelector(".files-op")).toBeNull();
    });

    it("says why srv stopped an op itself", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        setClipboard({ kind: "copy", paths: ["D:\\x"] });
        fireEvent.keyDown(v.list(), { key: "v", ctrlKey: true });
        await waitFor(() => expect(h.rpc.FsOpStartCommand).toHaveBeenCalled());
        opEvent({ state: "canceled", error: "No one answered about “x”, so the operation stopped." });
        await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toBe("No one answered about “x”, so the operation stopped."));
    });

    it("keeps a cut when srv refuses the move", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        h.rpc.FsOpStartCommand.mockRejectedValueOnce(new Error("Can't copy a folder into itself."));
        setClipboard({ kind: "cut", paths: ["C:\\Users\\a"] });
        fireEvent.keyDown(v.list(), { key: "v", ctrlKey: true });
        await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toBe("Can't copy a folder into itself."));
        expect(clipboard()).toEqual({ kind: "cut", paths: ["C:\\Users\\a"] });
    });

    it("reports items that failed", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        setClipboard({ kind: "copy", paths: ["D:\\a", "D:\\b"] });
        fireEvent.keyDown(v.list(), { key: "v", ctrlKey: true });
        await waitFor(() => expect(h.rpc.FsOpStartCommand).toHaveBeenCalled());
        opEvent({ state: "done", done_items: 2, total_items: 2, failures: [{ path: "D:\\b", ok: false, error: "Access denied." }] });
        await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toBe("Copied 1 of 2; b: Access denied."));
    });
});

describe("the Files pane: dragging files (§8.2)", () => {
    let uninstall: () => void;
    beforeEach(() => {
        uninstall = installFileDropController(window);
    });
    afterEach(() => {
        endPathDrag();
        uninstall();
    });

    it("a row dropped on a folder row moves into that folder, even within the same pane", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        const pane = document.createElement("div");
        pane.setAttribute("data-role", "pane");
        pane.setAttribute("data-blockid", "b1");
        pane.getClientRects = () => [{}] as unknown as DOMRectList;
        pane.appendChild(v.container);
        document.body.appendChild(pane);
        const dt = { setData: () => {}, effectAllowed: "", types: [PATHS_MIME], items: [], files: [], dropEffect: "" };
        beginPathDrag(dt as unknown as DataTransfer, [`${HOME}\\b.txt`], "b1");
        fireEvent.dragOver(v.row("src"));
        await waitFor(() => expect(v.row("src").classList.contains("files-row-droptarget")).toBe(true));
        const drop = new Event("drop", { bubbles: true, cancelable: true });
        Object.defineProperty(drop, "dataTransfer", { value: dt });
        v.row("src").dispatchEvent(drop);
        await waitFor(() =>
            expect(h.rpc.FsOpStartCommand.mock.lastCall?.[1]).toEqual({ kind: "move", sources: [`${HOME}\\b.txt`], dest_dir: `${HOME}\\src`, block_id: "b1" })
        );
        // Over a folder, then over blank space: the folder is no longer the
        // target, and a drop there goes nowhere (ReAgent on #4224).
        h.rpc.FsOpStartCommand.mockClear();
        beginPathDrag(dt as unknown as DataTransfer, [`${HOME}\\b.txt`], "b1");
        fireEvent.dragOver(v.row("src"));
        await waitFor(() => expect(v.row("src").classList.contains("files-row-droptarget")).toBe(true));
        fireEvent.dragOver(v.list());
        await waitFor(() => expect(v.row("src").classList.contains("files-row-droptarget")).toBe(false));
        const dropBlank = new Event("drop", { bubbles: true, cancelable: true });
        Object.defineProperty(dropBlank, "dataTransfer", { value: dt });
        v.list().dispatchEvent(dropBlank);
        await new Promise((r) => setTimeout(r, 20));
        expect(h.rpc.FsOpStartCommand).not.toHaveBeenCalled();
        // Dropped on the pane itself (not a folder), it stays where it is.
        h.rpc.FsOpStartCommand.mockClear();
        beginPathDrag(dt as unknown as DataTransfer, [`${HOME}\\b.txt`], "b1");
        const drop2 = new Event("drop", { bubbles: true, cancelable: true });
        Object.defineProperty(drop2, "dataTransfer", { value: dt });
        v.list().dispatchEvent(drop2);
        await new Promise((r) => setTimeout(r, 20));
        expect(h.rpc.FsOpStartCommand).not.toHaveBeenCalled();
        pane.remove();
    });

    it("a dragged row carries the selection's paths", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("a2.md"));
        fireEvent.click(v.row("b.txt"), { shiftKey: true });
        const data = new Map<string, string>();
        const dt = { setData: (k: string, val: string) => data.set(k, val), effectAllowed: "" };
        fireEvent.dragStart(v.row("b.txt"), { dataTransfer: dt });
        expect(JSON.parse(data.get(PATHS_MIME)!)).toEqual([`${HOME}\\a2.md`, `${HOME}\\a10.md`, `${HOME}\\b.txt`]);
    });

    it("a row dropped on another Files pane on the same drive is moved there", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        // The pane is the drop target; the drag came from another Files pane.
        const pane = document.createElement("div");
        pane.setAttribute("data-role", "pane");
        pane.setAttribute("data-blockid", "b1");
        pane.getClientRects = () => [{}] as unknown as DOMRectList;
        document.body.appendChild(pane);
        const dt = { setData: () => {}, effectAllowed: "", types: [PATHS_MIME], items: [], files: [], dropEffect: "" };
        beginPathDrag(dt as unknown as DataTransfer, ["C:\\other\\x.txt"], "another-files");
        const drop = new Event("drop", { bubbles: true, cancelable: true });
        Object.defineProperty(drop, "dataTransfer", { value: dt });
        pane.dispatchEvent(drop);
        await waitFor(() =>
            expect(h.rpc.FsOpStartCommand.mock.lastCall?.[1]).toEqual({ kind: "move", sources: ["C:\\other\\x.txt"], dest_dir: HOME, block_id: "b1" })
        );
        pane.remove();
    });

    describe("undo for a move", () => {
        const opEvent = (data: Record<string, unknown>) =>
            h.state.byType.get("files:op")?.forEach((fn) => fn({ data: { op_id: "op1", kind: "copy", done_items: 0, total_items: 1, done_bytes: 0, total_bytes: 0, ...data } }));
        const SRC = `${HOME}\\src`;
        const moved = async (v: ReturnType<typeof mount>, extra: FsEntry[] = []) => {
            await waitFor(() => expect(v.names()).toHaveLength(4));
            await v.model.transfer("move", [`${HOME}\\b.txt`], SRC);
            // What srv did: the item landed in the destination.
            h.state.dirs.set(SRC, [f("main.rs"), f("b.txt"), ...extra]);
            opEvent({ kind: "move", state: "done", done_items: 1 });
        };
        const undoButton = (v: ReturnType<typeof mount>) => v.container.querySelector(".files-status-undo") as HTMLElement | null;

        it("offers Undo for a move that went to plan, and moves the item back where it was", async () => {
            const v = mount();
            await moved(v);
            await waitFor(() => expect(undoButton(v)).not.toBeNull());
            // What srv did: b.txt left Home and is in src.
            h.state.dirs.set(HOME, [d("src")]);
            h.state.dirs.set(SRC, [f("main.rs"), f("b.txt")]);
            h.rpc.FsOpStartCommand.mockClear();
            fireEvent.click(undoButton(v)!);
            await waitFor(() =>
                expect(h.rpc.FsOpStartCommand.mock.lastCall?.[1]).toEqual({ kind: "move", sources: [`${SRC}\\b.txt`], dest_dir: HOME, block_id: "b1" })
            );
        });

        it("offers no Undo when the destination already had that name: a Replace or Keep both could have happened", async () => {
            h.state.dirs.set(SRC, [f("main.rs"), f("B.TXT")]);
            const v = mount();
            await moved(v);
            expect(v.container.querySelector(".files-status")?.textContent).toContain("Moved");
            expect(undoButton(v)).toBeNull();
            await v.model.undo();
            expect(v.container.querySelector(".files-status")?.textContent).toContain("Nothing to undo");
        });

        it("offers no Undo when a conflict answered while the move ran left the item under another name", async () => {
            const v = mount();
            // Something created b.txt in src after the check, so the moved one was kept as "b (2).txt".
            await moved(v, [f("b (2).txt")]);
            await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toContain("Moved"));
            await new Promise((resolve) => setTimeout(resolve, 50));
            expect(undoButton(v)).toBeNull();
            await v.model.undo();
            expect(v.container.querySelector(".files-status")?.textContent).toContain("Nothing to undo");
        });

        describe("a folder moved", () => {
            const DOCS = `${HOME}\\docs`;
            const movedFolder = async (v: ReturnType<typeof mount>, landed: FsEntry[]) => {
                await waitFor(() => expect(v.names()).toHaveLength(5));
                await v.model.transfer("move", [DOCS], SRC);
                // What srv did: the folder is in src, with what it holds there.
                h.state.dirs.set(SRC, [f("main.rs"), d("docs")]);
                h.state.dirs.set(`${SRC}\\docs`, landed);
                opEvent({ kind: "move", state: "done", done_items: 1 });
            };
            beforeEach(() => {
                h.state.dirs.set(HOME, [f("b.txt"), d("src"), d("docs"), f("a10.md"), f("a2.md")]);
                h.state.dirs.set(DOCS, [f("a.md")]);
            });

            it("is offered Undo when it holds what it held", async () => {
                const v = mount();
                await movedFolder(v, [f("a.md")]);
                await waitFor(() => expect(undoButton(v)).not.toBeNull());
            });

            it("is offered no Undo when it was merged into a folder of that name that held other files", async () => {
                const v = mount();
                await movedFolder(v, [f("a.md"), f("other.txt")]);
                await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toContain("Moved"));
                await new Promise((resolve) => setTimeout(resolve, 50));
                expect(undoButton(v)).toBeNull();
            });
        });

        it("does not start a move whose pane changed host while the destination was being read", async () => {
            const v = mount();
            await waitFor(() => expect(v.names()).toHaveLength(4));
            const real = h.rpc.FsListCommand.getMockImplementation()!;
            let release!: () => void;
            const gate = new Promise<void>((resolve) => (release = resolve));
            h.rpc.FsListCommand.mockImplementationOnce(async (c: unknown, req: { path: string; cursor?: string }) => {
                const out = await real(c, req);
                await gate;
                return out;
            });
            h.rpc.FsOpStartCommand.mockClear();
            const started = v.model.transfer("move", [`${HOME}\\b.txt`], SRC);
            void v.model.openOn("user@box", "~");
            release();
            expect(await started).toBe(false);
            expect(h.rpc.FsOpStartCommand).not.toHaveBeenCalled();
        });

        it("offers no Undo for a copy, nor for a move that was canceled", async () => {
            const v = mount();
            await waitFor(() => expect(v.names()).toHaveLength(4));
            await v.model.transfer("copy", [`${HOME}\\b.txt`], SRC);
            opEvent({ state: "done", done_items: 1 });
            await v.model.transfer("move", [`${HOME}\\a2.md`], SRC);
            opEvent({ kind: "move", state: "canceled", done_items: 0 });
            await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toContain("canceled"));
            expect(undoButton(v)).toBeNull();
        });

        it("leaves out an item srv reports as failed", async () => {
            const v = mount();
            await waitFor(() => expect(v.names()).toHaveLength(4));
            await v.model.transfer("move", [`${HOME}\\b.txt`, `${HOME}\\a2.md`], SRC);
            h.state.dirs.set(SRC, [f("main.rs"), f("b.txt")]);
            opEvent({ kind: "move", state: "done", done_items: 2, total_items: 2, failures: [{ path: `${HOME}\\a2.md`, ok: false, error: "in use" }] });
            await waitFor(() => expect(undoButton(v)).not.toBeNull());
            h.state.dirs.set(HOME, [d("src"), f("a2.md")]);
            h.state.dirs.set(SRC, [f("main.rs"), f("b.txt")]);
            h.rpc.FsOpStartCommand.mockClear();
            await v.model.undo();
            expect(h.rpc.FsOpStartCommand.mock.calls.map((c) => (c[1] as { sources: string[] }).sources)).toEqual([[`${SRC}\\b.txt`]]);
        });

        it("says so, and moves nothing, when the items are no longer where the move left them", async () => {
            const v = mount();
            await moved(v);
            await waitFor(() => expect(undoButton(v)).not.toBeNull());
            // Nothing changed on disk since: b.txt is still in Home and not in src.
            h.rpc.FsOpStartCommand.mockClear();
            await v.model.undo();
            expect(h.rpc.FsOpStartCommand).not.toHaveBeenCalled();
            expect(v.container.querySelector(".files-status")?.textContent).toContain("Can't undo that move");
        });
    });
});

describe("the Files pane: git markers", () => {
    it("marks changed entries, dims ignored ones, and shows the branch", async () => {
        h.rpc.FsGitStatusCommand.mockResolvedValue({
            in_repo: true,
            branch: "main",
            ahead: 1,
            behind: 2,
            changes: 3,
            entries: [
                { name: "b.txt", state: "modified" },
                { name: "src", state: "untracked" },
                { name: "a10.md", state: "ignored" },
            ],
        });
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        await waitFor(() => expect(v.row("b.txt").querySelector(".files-git")?.textContent).toBe("M"));
        expect(h.rpc.FsGitStatusCommand.mock.lastCall?.[1]).toEqual({ path: HOME, block_id: "b1" });
        expect(v.row("src").querySelector(".files-git-untracked")?.textContent).toBe("U");
        expect(v.row("a10.md").classList.contains("files-row-ignored")).toBe(true);
        expect(v.row("a10.md").querySelector(".files-git")).toBeNull();
        expect(v.container.querySelector(".files-git-summary")?.textContent).toContain("main ↑1 ↓2 · 3 changes");
        h.rpc.FsGitStatusCommand.mockResolvedValue({ in_repo: false, entries: [], changes: 0 });
    });

    it("shows nothing outside a repository", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        await waitFor(() => expect(h.rpc.FsGitStatusCommand).toHaveBeenCalled());
        expect(v.container.querySelector(".files-git, .files-git-summary")).toBeNull();
    });
});

describe("the Files pane: touched by an agent (§8.4)", () => {
    afterEach(resetTouchedForTests);

    it("moves the badge's colour to read on the pane's backdrop, in the list and in the grid", async () => {
        const derived = deriveBuiltin("yellow", "light")!;
        const pale = { id: "yellow", derived } as unknown as ResolvedBackdrop;
        const hexOf = (rgb: string) => "#" + rgb.match(/\d+/g)!.map((n) => Number(n).toString(16).padStart(2, "0")).join("");
        const readsOnPane = (dot: HTMLElement) => {
            for (const layer of Object.values(derived.surfaces)) expect(contrastRatio(hexOf(dot.style.backgroundColor), layer)).toBeGreaterThanOrEqual(4.5);
        };
        noteToolCall({ blockId: "agent-1", agentName: "Korp", color: "#fde047" }, { id: "w1", tool: "Write", params: { file_path: `${HOME}\\b.txt` } });
        noteToolResult("w1", "success");
        const list = mount({}, undefined, pale);
        await waitFor(() => expect(list.row("b.txt")?.querySelector(".files-touch")).toBeTruthy());
        readsOnPane(list.row("b.txt").querySelector(".files-touch") as HTMLElement);
        list.unmount();
        const grid = mount({ "files:view": "grid" }, undefined, pale);
        await waitFor(() => expect(grid.container.querySelector(".files-tile-touch")).not.toBeNull());
        readsOnPane(grid.container.querySelector(".files-tile-touch") as HTMLElement);
    });

    it("badges a file an agent just wrote, and the folder holding one, in the agent's colour", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        noteToolCall({ blockId: "agent-1", agentName: "Korp", color: "#ff8800" }, { id: "w1", tool: "Write", params: { file_path: `${HOME}\\b.txt` } });
        noteToolResult("w1", "success");
        noteToolCall({ blockId: "agent-1", agentName: "Korp" }, { id: "e1", tool: "Edit", params: { file_path: `${HOME}\\src\\deep\\x.rs` } });
        noteToolResult("e1", "success");
        await waitFor(() => expect(v.row("b.txt").querySelector(".files-touch")).not.toBeNull());
        const dot = v.row("b.txt").querySelector(".files-touch") as HTMLElement;
        expect(dot.style.backgroundColor).toBe("rgb(255, 136, 0)");
        expect(dot.getAttribute("data-hover-tip")).toBe("Changed by Korp, just now (Write)");
        expect(v.row("src").querySelector(".files-touch")?.getAttribute("data-hover-tip")).toBe("Something inside was changed by Korp, just now (Edit)");
        expect(v.row("a2.md").querySelector(".files-touch")).toBeNull();
    });
});

describe("the Files pane: grid view (§5.2)", () => {
    beforeEach(() => {
        resetThumbnailsForTests();
        media.blob.mockClear();
        (URL as unknown as { createObjectURL: unknown }).createObjectURL ??= () => "blob:x";
        (URL as unknown as { revokeObjectURL: unknown }).revokeObjectURL ??= () => {};
    });

    const tiles = (v: ReturnType<typeof mount>) => [...v.container.querySelectorAll(".files-tile .files-tile-name")].map((n) => n.textContent);

    it("shows tiles, with thumbnails for images, and remembers the choice", async () => {
        h.state.dirs.set(HOME, [d("src"), f("a.png", { size: 10 }), f("b.txt"), f("huge.png", { size: 999_999_999 })]);
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.container.querySelector('[aria-label="Show as thumbnails"]')!);
        expect(v.meta()["files:view"]).toBe("grid");
        await waitFor(() => expect(tiles(v)).toEqual(["src", "a.png", "b.txt", "huge.png"]));
        await waitFor(() => expect(v.container.querySelectorAll(".files-tile-thumb")).toHaveLength(1));
        // Too big to fetch for a thumbnail: an icon.
        expect(media.blob).toHaveBeenCalledTimes(1);
        expect(media.blob.mock.calls[0][0]).toBe(`${HOME}\\a.png`);
        fireEvent.click(v.container.querySelector('[aria-label="Show as a list"]')!);
        await waitFor(() => expect(v.container.querySelector(".files-grid")).toBeNull());
        expect(v.meta()["files:view"]).toBeUndefined();
    });

    it("moves by a tile with left and right, and by a row with up and down", async () => {
        h.state.dirs.set(HOME, Array.from({ length: 12 }, (_, i) => f(`f${String(i).padStart(2, "0")}.txt`)));
        const v = mount({ "files:view": "grid" });
        await waitFor(() => expect(tiles(v)).toHaveLength(12));
        // A 600 px list fits five 112 px tiles a row.
        fireEvent.keyDown(v.list(), { key: "ArrowRight" });
        expect(v.model.selection().focus).toBe("f00.txt");
        fireEvent.keyDown(v.list(), { key: "ArrowRight" });
        expect(v.model.selection().focus).toBe("f01.txt");
        fireEvent.keyDown(v.list(), { key: "ArrowDown" });
        expect(v.model.selection().focus).toBe("f06.txt");
        fireEvent.keyDown(v.list(), { key: "ArrowLeft" });
        expect(v.model.selection().focus).toBe("f05.txt");
        fireEvent.keyDown(v.list(), { key: "ArrowUp" });
        expect(v.model.selection().focus).toBe("f00.txt");
    });

    it("opens a tile on double-click, like a row", async () => {
        const v = mount({ "files:view": "grid" });
        await waitFor(() => expect(tiles(v)).toHaveLength(4));
        const src = [...v.container.querySelectorAll(".files-tile")].find((t) => t.textContent?.includes("src"))!;
        fireEvent.dblClick(src);
        await waitFor(() => expect(tiles(v)).toEqual(["main.rs"]));
    });
});

describe("the Files pane: pane tabs", () => {
    beforeEach(() => {
        tabs.opened = [];
        tabs.closeResult = true;
        tabs.closeError = "";
    });

    it("Ctrl+Enter and middle-click open a folder in a new tab; Ctrl+T opens this one", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("src"));
        fireEvent.keyDown(v.list(), { key: "Enter", ctrlKey: true });
        fireEvent(v.row("src"), new MouseEvent("auxclick", { bubbles: true, button: 1 }));
        fireEvent.keyDown(v.list(), { key: "t", ctrlKey: true });
        await waitFor(() =>
            expect(tabs.opened).toEqual([
                ["b1", `${HOME}\\src`],
                ["b1", `${HOME}\\src`],
                ["b1", HOME],
            ])
        );
        // Middle-click on a file does nothing special.
        fireEvent(v.row("b.txt"), new MouseEvent("auxclick", { bubbles: true, button: 1 }));
        expect(tabs.opened).toHaveLength(3);
    });

    it("stops middle-click autoscroll over a folder, so its auxclick arrives on Windows", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        const press = (name: string) => {
            const e = new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 1 });
            v.row(name).dispatchEvent(e);
            return e.defaultPrevented;
        };
        expect(press("src")).toBe(true);
        // Over a file, and for the left button, the press is left alone.
        expect(press("b.txt")).toBe(false);
        const left = new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0 });
        v.row("src").dispatchEvent(left);
        expect(left.defaultPrevented).toBe(false);
    });

    it("Ctrl+W on the pane's only tab says so instead of closing the pane", async () => {
        tabs.closeResult = false;
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.keyDown(v.list(), { key: "w", ctrlKey: true });
        await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toBe("This is the pane's only tab. Use the pane's × to close it."));
    });

    it("says why when a tab can't be closed (muxreview on #4227)", async () => {
        tabs.closeError = "layout save failed";
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.keyDown(v.list(), { key: "w", ctrlKey: true });
        await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toBe("Couldn't close this tab: layout save failed"));
    });

    it("offers Open in new tab for folders", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.contextMenu(v.row("src"));
        fireEvent.click(await waitFor(() => screen.getByText("Open in new tab")));
        await waitFor(() => expect(tabs.opened).toEqual([["b1", `${HOME}\\src`]]));
    });
});

describe("the Files pane: live", () => {
    it("re-lists when srv says the folder changed", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        h.state.dirs.set(HOME, [f("new.txt")]);
        h.state.handlers.forEach((fn) => fn({ data: { dir: HOME } }));
        await waitFor(() => expect(v.names()).toEqual(["new.txt"]));
    });

    it("drops a selected file that went away without a stale-read error, and keeps working", async () => {
        const errors: unknown[] = [];
        const onError = (e: ErrorEvent) => errors.push(e.error);
        window.addEventListener("error", onError);
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        // Select every row, so the re-list below prunes the selection in the
        // same update as it drops the rows.
        fireEvent.keyDown(v.list(), { key: "a", ctrlKey: true });
        await waitFor(() => expect(v.model.selection().names.size).toBe(4));
        h.state.dirs.set(HOME, [f("b.txt")]);
        h.state.handlers.forEach((fn) => fn({ data: { dir: HOME } }));
        await waitFor(() => expect(v.names()).toEqual(["b.txt"]));
        expect([...v.model.selection().names]).toEqual(["b.txt"]);
        // Still responsive afterwards.
        fireEvent.keyDown(v.list(), { key: "a", ctrlKey: true });
        await waitFor(() => expect(v.model.selection().names.size).toBe(1));
        window.removeEventListener("error", onError);
        expect(errors).toEqual([]);
    });

    it("waits until it's shown to re-list a change made while hidden", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        v.setVisibility("dormant");
        const calls = h.rpc.FsListCommand.mock.calls.length;
        h.state.dirs.set(HOME, [f("new.txt")]);
        h.state.handlers.forEach((fn) => fn({ data: { dir: HOME } }));
        expect(h.rpc.FsListCommand.mock.calls.length).toBe(calls);
        v.setVisibility("active");
        await waitFor(() => expect(v.names()).toEqual(["new.txt"]));
    });

    it("selects what OpenFiles asked for even when the request lands after the listing", async () => {
        const v = mount({ "files:path": HOME });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        await v.ctx.setMeta({ "files:select": ["a2.md"] });
        await waitFor(() => expect([...v.model.selection().names]).toEqual(["a2.md"]));
        expect(v.meta()["files:select"]).toBeUndefined();
    });

    it("selects what OpenFiles asked for, once", async () => {
        const v = mount({ "files:path": HOME, "files:select": ["C:\\Users\\a\\b.txt", "src"] });
        await waitFor(() => expect([...v.model.selection().names].sort()).toEqual(["b.txt", "src"]));
        expect(v.meta()["files:select"]).toBeUndefined();
    });
});

describe("the Files pane: macOS access prompts (§9.1)", () => {
    beforeEach(() => {
        setPlatform("darwin");
        localStorage.clear();
        h.rpc.FsPlacesCommand.mockResolvedValueOnce({
            home: "/Users/a",
            sep: "/",
            places: [
                { id: "home", label: "Home", path: "/Users/a", kind: "home" },
                { id: "documents", label: "Documents", path: "/Users/a/Documents", kind: "known" },
            ],
        });
        h.state.dirs.set("/Users/a/Documents", [f("cv.pdf")]);
    });
    afterEach(() => onSrvInfo({ version: "0.0.1", platform: "" }));

    it("asks nothing when the files are on a server that is not a Mac", async () => {
        onSrvInfo({ version: "0.0.1", platform: "linux" });
        const v = mount({ "files:path": "/Users/a/Documents" });
        await waitFor(() => expect(v.names()).toEqual(["cv.pdf"]));
        expect(v.container.querySelector(".files-notice")).toBeNull();
    });

    it("never lists a protected folder on restore: it waits for a click", async () => {
        const v = mount({ "files:path": "/Users/a/Documents" });
        await waitFor(() => expect(v.container.querySelector(".files-notice")?.textContent).toContain("macOS will ask to let AgentMux open your Documents folder"));
        expect(h.rpc.FsListCommand).not.toHaveBeenCalled();
        fireEvent.click(v.getByText("Open Documents"));
        await waitFor(() => expect(v.names()).toEqual(["cv.pdf"]));
    });

    it("explains before the prompt when the user clicks it in Places, too", async () => {
        h.state.dirs.set("/Users/a", [d("Documents")]);
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["Documents"]));
        fireEvent.click(v.getByText("Documents", { selector: ".files-place span" }));
        await waitFor(() => expect(v.getByText("Open Documents")).toBeTruthy());
        expect(h.rpc.FsListCommand.mock.calls.some((c) => (c[1] as { path: string }).path === "/Users/a/Documents")).toBe(false);
        fireEvent.click(v.getByText("Open Documents"));
        await waitFor(() => expect(v.names()).toEqual(["cv.pdf"]));
    });

    it("gates a protected folder however its path is spelled (muxreview on #4201)", async () => {
        h.state.dirs.set("/Users/a", [d("Documents")]);
        const v = mount({ "files:path": "/Users/a/Desktop/../Documents" });
        await waitFor(() => expect(v.getByText("Open Documents")).toBeTruthy());
        expect(h.rpc.FsListCommand).not.toHaveBeenCalled();
        cleanup();
        h.rpc.FsPlacesCommand.mockResolvedValueOnce({
            home: "/Users/a",
            sep: "/",
            places: [
                { id: "home", label: "Home", path: "/Users/a", kind: "home" },
                { id: "documents", label: "Documents", path: "/Users/a/Documents", kind: "known" },
            ],
        });
        const tilde = mount({ "files:path": "~/Documents" });
        await waitFor(() => expect(tilde.getByText("Open Documents")).toBeTruthy());
        expect(h.rpc.FsListCommand).not.toHaveBeenCalled();
    });

    it("Refresh, F5 and New folder don't list a gated folder (muxreview on #4201)", async () => {
        const v = mount({ "files:path": "/Users/a/Documents" });
        await waitFor(() => expect(v.getByText("Open Documents")).toBeTruthy());
        fireEvent.click(v.container.querySelector('[aria-label="Refresh (F5)"]')!);
        fireEvent.keyDown(v.list(), { key: "F5" });
        fireEvent.click(v.container.querySelector('[aria-label="New folder"]')!);
        await new Promise((r) => setTimeout(r, 20));
        expect(h.rpc.FsListCommand).not.toHaveBeenCalled();
        expect(h.rpc.FsCreateCommand).not.toHaveBeenCalled();
        expect(v.getByText("Open Documents")).toBeTruthy();
    });

    it("Try again works after macOS denies the folder (muxreview on #4201)", async () => {
        h.state.errors.set("/Users/a/Documents", { kind: "os_blocked", message: "Operation not permitted" });
        const v = mount({ "files:path": "/Users/a/Documents" });
        await waitFor(() => expect(v.getByText("Open Documents")).toBeTruthy());
        fireEvent.click(v.getByText("Open Documents"));
        await waitFor(() => expect(v.container.querySelector(".files-notice-error")?.textContent).toContain("macOS blocked AgentMux"));
        h.state.errors.clear();
        fireEvent.click(v.getByText("Try again"));
        await waitFor(() => expect(v.names()).toEqual(["cv.pdf"]));
    });

    it("ignores case, as APFS does (muxreview on #4201)", async () => {
        const v = mount({ "files:path": "~/documents" });
        await waitFor(() => expect(v.getByText("Open Documents")).toBeTruthy());
        expect(h.rpc.FsListCommand).not.toHaveBeenCalled();
    });

    it("lists it straight away once this release has opened it", async () => {
        const first = mount({ "files:path": "/Users/a/Documents" });
        await waitFor(() => expect(first.getByText("Open Documents")).toBeTruthy());
        fireEvent.click(first.getByText("Open Documents"));
        await waitFor(() => expect(first.names()).toEqual(["cv.pdf"]));
        cleanup();
        h.rpc.FsPlacesCommand.mockResolvedValueOnce({
            home: "/Users/a",
            sep: "/",
            places: [{ id: "documents", label: "Documents", path: "/Users/a/Documents", kind: "known" }],
        });
        const again = mount({ "files:path": "/Users/a/Documents" });
        await waitFor(() => expect(again.names()).toEqual(["cv.pdf"]));
    });
});

describe("the Files pane: registration", () => {
    it("registers as a keep-alive pane tab titled by its folder", () => {
        expect(filesPaneTab).toMatchObject({ view: "files", label: "Files", icon: "folder-open" });
        expect(filesPaneTab.capabilities?.lifecycle).toBe("keepAlive");
        expect(filesTitle({ "files:path": "C:\\Users\\a\\src" } as MetaType)).toBe("src");
        expect(filesTitle(undefined)).toBe("Files");
        void getPaneTab;
    });

    it("formats modified times", () => {
        const now = Date.UTC(2026, 9, 1, 12);
        expect(formatModified(now - 10_000, now)).toBe("just now");
        expect(formatModified(now - 5 * 60_000, now)).toBe("5 min ago");
        expect(formatModified(now - 3 * 3_600_000, now)).toBe("3 h ago");
        expect(formatModified(now - 30 * 3_600_000, now)).toBe("yesterday");
        expect(formatModified(undefined, now)).toBe("");
    });
});

describe("the Files pane: confined to an agent's workspace folder", () => {
    const ROOT = "C:\\work\\ws";
    const meta = { "files:root": ROOT, "files:path": ROOT };
    beforeEach(() => {
        h.state.dirs.set(ROOT, [d("src"), f("notes.md"), f("pic.png")]);
        h.state.dirs.set(`${ROOT}\\src`, [f("main.rs")]);
        h.state.dirs.set("C:\\work", [f("elsewhere.txt")]);
    });

    it("lists its folder naming its block, and loads no places", async () => {
        const v = mount(meta);
        await waitFor(() => expect(v.names()).toEqual(["src", "notes.md", "pic.png"]));
        expect(h.rpc.FsListCommand).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ path: ROOT, block_id: "b1" }), undefined);
        expect(h.rpc.FsPlacesCommand).not.toHaveBeenCalled();
    });

    it("goes into a folder of it, and never above it", async () => {
        const v = mount(meta);
        await waitFor(() => expect(v.names()).toHaveLength(3));
        await v.model.navigate(`${ROOT}\\src`);
        await waitFor(() => expect(v.names()).toEqual(["main.rs"]));
        await v.model.navigate("C:\\work");
        expect(v.model.path()).toBe(`${ROOT}\\src`);
        await v.model.navigate("C:\\work\\ws-other");
        expect(v.model.path()).toBe(`${ROOT}\\src`);
        v.model.goUp();
        await waitFor(() => expect(v.model.path()).toBe(ROOT));
        v.model.goUp();
        expect(v.model.path()).toBe(ROOT);
    });

    it("changes nothing: rename, new, trash, delete, copy, paste, undo are refused with a note", async () => {
        const v = mount(meta);
        await waitFor(() => expect(v.names()).toHaveLength(3));
        const entries = v.model.rawEntries();
        expect(await v.model.rename("notes.md", "x.md")).toBe(false);
        await v.model.createNew("file");
        await v.model.trash(entries);
        await v.model.deletePermanently(entries);
        v.model.copyToClipboard("copy", entries);
        await v.model.paste();
        await v.model.undo();
        expect(await v.model.transfer("copy", ["C:\\x"])).toBe(false);
        for (const call of [h.rpc.FsRenameCommand, h.rpc.FsCreateCommand, h.rpc.FsTrashCommand, h.rpc.FsDeleteCommand, h.rpc.FsOpStartCommand]) {
            expect(call).not.toHaveBeenCalled();
        }
        expect(clipboard()).toBeNull();
        expect(v.model.status()?.text).toContain("read-only");
    });

    it("previews a file and opens it in an Editor through srv, and opens no program, thumbnail or git", async () => {
        media.range.mockClear();
        (URL as unknown as { createObjectURL: unknown }).createObjectURL ??= () => "blob:x";
        const v = mount({ ...meta, "files:preview": true });
        await waitFor(() => expect(v.names()).toHaveLength(3));
        expect(v.model.showPreview()).toBe(true);
        // The preview and the open both name this pane, so srv checks the path against its folder.
        fireEvent.click(v.row("notes.md"));
        await waitFor(() => expect(media.range).toHaveBeenCalledWith(`${ROOT}\\notes.md`, 0, 256 * 1024 - 1, expect.objectContaining({ blockId: "b1" })));
        fireEvent.dblClick(v.row("notes.md"));
        await waitFor(() =>
            expect(h.rpcCall).toHaveBeenCalledWith(
                "pane.open",
                { view: "editor", file: `${ROOT}\\notes.md`, split_direction: "right", split_reference_block_id: "b1" },
                {}
            )
        );
        h.rpcCall.mockClear();
        h.state.dirs.set(ROOT, [f("setup.exe"), f("report.docx")]);
        v.model.refresh();
        await waitFor(() => expect(v.names()).toEqual(["report.docx", "setup.exe"]));
        fireEvent.dblClick(v.row("setup.exe"));
        fireEvent.dblClick(v.row("report.docx"));
        await Promise.resolve();
        expect(h.rpcCall).not.toHaveBeenCalledWith("pane.open", expect.anything(), expect.anything());
        expect(h.rpc.FsOpenCommand).not.toHaveBeenCalled();
        // (Other tests' panes may still ask about their own folders.)
        expect(h.rpc.FsGitStatusCommand).not.toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ path: expect.stringContaining(ROOT) }));
        expect(media.blob).not.toHaveBeenCalled();
        expect(v.model.status()?.text).toContain("read-only");
    });
});

describe("the Files pane: a narrow pane (#47504)", () => {
    const toolbar = (v: ReturnType<typeof mount>) => v.container.querySelector(".files-toolbar") as HTMLElement;
    const header = (v: ReturnType<typeof mount>) => v.container.querySelector(".files-header") as HTMLElement;
    const menuRows = () => [...document.body.querySelectorAll(".ctx-menu .ctx-menu-item")] as HTMLElement[];
    const menuLabels = () => menuRows().map((row) => row.querySelector(".ctx-menu-label")?.textContent);
    /** The fitting after mount runs in a frame: wait it out, so it does not undo a tier a test sets. */
    const frame = () => new Promise((done) => requestAnimationFrame(() => done(null)));
    const openMore = (v: ReturnType<typeof mount>, tier: string) => {
        fireEvent.keyDown(document.body, { key: "Escape" });
        toolbar(v).setAttribute("data-fit", tier);
        fireEvent.click(v.container.querySelector('[aria-label="More"]')!);
    };

    it("steps the toolbar and the column header down to the first tier that fits their width", async () => {
        // jsdom lays nothing out: these are the widths each row needs at each tier, in a 280 px pane.
        const needs: Record<string, Record<string, number>> = {
            "files-toolbar": { "": 300, less: 272, least: 216, bare: 160 },
            "files-header": { "": 484, kind: 344, size: 242, modified: 132 },
        };
        const needed = (el: Element): number => {
            const row = Object.keys(needs).find((name) => el.classList.contains(name));
            return row ? needs[row][el.getAttribute("data-fit") ?? ""] : 0;
        };
        const scroll = vi.spyOn(Element.prototype, "scrollWidth", "get").mockImplementation(function (this: Element) {
            return needed(this);
        });
        const client = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(278);
        try {
            const v = mount();
            await waitFor(() => expect(v.names()).toHaveLength(4));
            await frame();
            // The view toggles are in More; New folder, Refresh, Back and Forward are still buttons.
            expect(toolbar(v).getAttribute("data-fit")).toBe("less");
            // Name and Modified: Kind and Size have no room.
            expect(header(v).getAttribute("data-fit")).toBe("size");
        } finally {
            scroll.mockRestore();
            client.mockRestore();
        }
    });

    it("keeps the path at its end when the path row gets narrower, so the folder you are in stays in view", async () => {
        const watching = new Map<Element, () => void>();
        vi.stubGlobal(
            "ResizeObserver",
            class {
                constructor(private cb: () => void) {}
                observe(el: Element) {
                    watching.set(el, this.cb);
                }
                unobserve(el: Element) {
                    watching.delete(el);
                }
                disconnect() {}
            }
        );
        try {
            const v = mount();
            await waitFor(() => expect(v.names()).toHaveLength(4));
            const crumbs = v.container.querySelector(".files-breadcrumb") as HTMLElement;
            expect(watching.has(crumbs)).toBe(true);
            // The row got narrower: its content is now 300 px wide and it was showing its start.
            Object.defineProperty(crumbs, "scrollWidth", { configurable: true, get: () => 300 });
            crumbs.scrollLeft = 0;
            watching.get(crumbs)!();
            expect(crumbs.scrollLeft).toBe(300);
        } finally {
            vi.unstubAllGlobals();
        }
    });

    it("leaves a toolbar and a header with room as they are", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        await frame();
        expect(toolbar(v).hasAttribute("data-fit")).toBe(false);
        expect(header(v).hasAttribute("data-fit")).toBe(false);
    });

    it("offers in the More menu the buttons the toolbar's tier has hidden, a group to each tier", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        await frame();
        openMore(v, "less");
        expect(menuLabels()).toEqual(["Show hidden files", "Show as thumbnails"]);
        openMore(v, "least");
        expect(menuLabels()).toEqual(["New folder", "Refresh", "Show hidden files", "Show as thumbnails"]);
        openMore(v, "bare");
        expect(menuLabels()).toEqual(["Back", "Forward", "New folder", "Refresh", "Show hidden files", "Show as thumbnails"]);
        // Nowhere to go back or forward to yet, as the buttons would say.
        expect(menuRows().slice(0, 2).every((row) => row.classList.contains("ctx-menu-item--disabled"))).toBe(true);
    });

    it("does from the More menu what the hidden button does, and says what it will do next", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        await frame();
        openMore(v, "less");
        fireEvent.click(menuRows()[0]);
        await waitFor(() => expect(v.names()).toContain(".env"));
        expect(v.meta()["files:hidden"]).toBe(true);
        openMore(v, "less");
        expect(menuLabels()).toEqual(["Hide hidden files", "Show as thumbnails"]);
        fireEvent.click(menuRows()[1]);
        await waitFor(() => expect(v.container.querySelector(".files-grid")).toBeTruthy());
        openMore(v, "less");
        expect(menuLabels()).toEqual(["Hide hidden files", "Show as a list"]);
    });
});

describe("the Files pane: tree view", () => {
    const SRC = `${HOME}\\src`;
    const LIB = `${SRC}\\lib`;
    const changed = (dir: string) => h.state.byType.get("files:changed")?.forEach((fn) => fn({ data: { dir } }));
    const twisty = (v: ReturnType<typeof mount>, label: string) => v.container.querySelector(`[aria-label="${label}"]`) as HTMLElement;
    const indentOf = (v: ReturnType<typeof mount>, name: string) =>
        (v.row(name).querySelector(".files-tree-indent") as HTMLElement | null)?.style.width;
    const key = (v: ReturnType<typeof mount>, k: string) => fireEvent.keyDown(v.list(), { key: k });
    const focused = (v: ReturnType<typeof mount>) => v.model.selection().focus;

    beforeEach(() => {
        h.state.dirs.set(SRC, [f("main.rs"), d("lib")]);
        h.state.dirs.set(LIB, [f("util.ts")]);
    });

    it("is off until chosen, and the folder menu turns it on and off", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        expect(v.container.querySelector(".files-twisty")).toBeNull();
        v.model.toggleTree();
        await waitFor(() => expect(v.meta()["files:tree"]).toBe(true));
        await waitFor(() => expect(twisty(v, "Open src")).not.toBeNull());
        v.model.toggleTree();
        await waitFor(() => expect(v.meta()["files:tree"]).toBeUndefined());
        expect(v.container.querySelector(".files-twisty")).toBeNull();
    });

    it("opens a folder in place under its row, indented, and closes it again", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toEqual(["src", "a2.md", "a10.md", "b.txt"]));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toEqual(["src", "lib", "main.rs", "a2.md", "a10.md", "b.txt"]));
        expect(indentOf(v, "src")).toBe("0px");
        expect(indentOf(v, "lib")).toBe("16px");
        // The folder is watched while it is open, and only then.
        expect(h.rpc.FsWatchCommand).toHaveBeenCalledWith(expect.anything(), { path: SRC, block_id: "b1" });
        fireEvent.click(twisty(v, "Close src"));
        await waitFor(() => expect(v.names()).toEqual(["src", "a2.md", "a10.md", "b.txt"]));
        expect(h.rpc.FsUnwatchCommand).toHaveBeenCalled();
    });

    it("opens folders inside folders, and closing the outer one closes the inner", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(twisty(v, "Open lib")).not.toBeNull());
        fireEvent.click(twisty(v, "Open lib"));
        await waitFor(() => expect(v.names()).toContain("util.ts"));
        expect(indentOf(v, "util.ts")).toBe("32px");
        fireEvent.click(twisty(v, "Close src"));
        await waitFor(() => expect(v.names()).toEqual(["src", "a2.md", "a10.md", "b.txt"]));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("lib"));
        expect(v.names()).not.toContain("util.ts");
    });

    it("moves with Right and Left: open, step in, open, close, step out, close", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(v.row("src"));
        key(v, "ArrowRight");
        await waitFor(() => expect(v.names()).toContain("lib"));
        key(v, "ArrowRight");
        expect(focused(v)).toBe("src/lib");
        key(v, "ArrowRight");
        await waitFor(() => expect(v.names()).toContain("util.ts"));
        key(v, "ArrowLeft");
        await waitFor(() => expect(v.names()).not.toContain("util.ts"));
        expect(focused(v)).toBe("src/lib");
        key(v, "ArrowLeft");
        expect(focused(v)).toBe("src");
        key(v, "ArrowLeft");
        await waitFor(() => expect(v.names()).toEqual(["src", "a2.md", "a10.md", "b.txt"]));
    });

    it("keeps the selection on the folder when what was selected inside it closes with it", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        fireEvent.click(v.row("main.rs"));
        expect(focused(v)).toBe("src/main.rs");
        fireEvent.click(twisty(v, "Close src"));
        await waitFor(() => expect(v.names()).toHaveLength(4));
        expect([...v.model.selection().names]).toEqual(["src"]);
        expect(focused(v)).toBe("src");
    });

    it("acts on a row inside a folder by its real path", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        expect(v.model.pathOf("src/main.rs")).toBe(`${SRC}\\main.rs`);
        // srv has renamed it by the time the folder is listed again.
        h.state.dirs.set(SRC, [f("app.rs"), d("lib")]);
        await v.model.rename("src/main.rs", "app.rs");
        expect(h.rpc.FsRenameCommand).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ path: `${SRC}\\main.rs`, new_name: "app.rs" }));
        expect(focused(v)).toBe("src/app.rs");
    });

    it("re-lists an open folder when it changes on disk", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        h.state.dirs.set(SRC, [f("main.rs"), f("new.rs"), d("lib")]);
        changed(SRC);
        await waitFor(() => expect(v.names()).toContain("new.rs"));
    });

    it("shows the matches of the shown folder alone while a filter is typed, and the open folders after", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        v.model.setFilter("txt");
        await waitFor(() => expect(v.names()).toEqual(["b.txt"]));
        v.model.setFilter("");
        await waitFor(() => expect(v.names()).toContain("main.rs"));
    });

    it("closes the open folders when another folder is shown", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        fireEvent.dblClick(v.row("src"));
        await waitFor(() => expect(v.names()).toEqual(["lib", "main.rs"]));
        h.rpc.FsUnwatchCommand.mockClear();
        await v.model.navigate(HOME);
        await waitFor(() => expect(v.names()).toEqual(["src", "a2.md", "a10.md", "b.txt"]));
    });

    it("says why a folder can't be opened, and leaves it closed", async () => {
        h.state.errors.set(SRC, { kind: "permission_denied", message: "Access is denied." });
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.container.querySelector(".files-status")?.textContent).toContain("Couldn't open src"));
        expect(v.names()).toEqual(["src", "a2.md", "a10.md", "b.txt"]);
        expect(twisty(v, "Open src")).not.toBeNull();
    });

    it("has no tree on the grid: choosing the tree leaves the grid for the list", async () => {
        const v = mount({ "files:view": "grid" });
        await waitFor(() => expect(v.container.querySelector(".files-grid")).not.toBeNull());
        v.model.toggleTree();
        await waitFor(() => expect(v.meta()["files:tree"]).toBe(true));
        expect(v.meta()["files:view"]).toBeUndefined();
    });
});

describe("the Files pane: tree view, folders that change under it", () => {
    const SRC = `${HOME}\\src`;
    const LIB = `${SRC}\\lib`;
    const changed = (dir: string) => h.state.byType.get("files:changed")?.forEach((fn) => fn({ data: { dir } }));
    const twisty = (v: ReturnType<typeof mount>, label: string) => v.container.querySelector(`[aria-label="${label}"]`) as HTMLElement;

    beforeEach(() => {
        h.state.dirs.set(SRC, [f("main.rs"), d("lib")]);
        h.state.dirs.set(LIB, [f("util.ts")]);
    });

    it("closes an open folder that was renamed or deleted, with no error, and stops watching it", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        // The folder is renamed on disk, and the pane is refreshed (as it is after the person's own rename).
        h.state.dirs.set(HOME, [f("b.txt"), d("source"), f("a10.md"), f("a2.md")]);
        h.state.dirs.delete(SRC);
        h.state.errors.set(SRC, { kind: "not_found", message: "gone" });
        v.model.refresh();
        await waitFor(() => expect(v.names()).toEqual(["source", "a2.md", "a10.md", "b.txt"]));
        await waitFor(() => expect(h.rpc.FsUnwatchCommand).toHaveBeenCalled());
        expect(v.container.querySelector(".files-status")?.textContent ?? "").not.toContain("Couldn't open");
        // A folder of the old name coming back is a closed folder, not one that silently reopens.
        h.state.errors.delete(SRC);
        h.state.dirs.set(HOME, [f("b.txt"), d("src"), f("a10.md"), f("a2.md")]);
        h.state.dirs.set(SRC, [f("main.rs")]);
        v.model.refresh();
        await waitFor(() => expect(v.names()).toEqual(["src", "a2.md", "a10.md", "b.txt"]));
        expect(twisty(v, "Open src")).not.toBeNull();
    });

    it("keeps the newest listing of an open folder when an older one ends last", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        const real = h.rpc.FsListCommand.getMockImplementation()!;
        let release!: () => void;
        const slow = new Promise<void>((resolve) => (release = resolve));
        // The first listing of src is held back after it has read the folder as it was.
        h.rpc.FsListCommand.mockImplementationOnce(async (c: unknown, req: { path: string; cursor?: string }) => {
            const old = await real(c, req);
            await slow;
            return old;
        });
        fireEvent.click(twisty(v, "Open src"));
        h.state.dirs.set(SRC, [f("main.rs"), d("lib"), f("new.txt")]);
        changed(SRC);
        await waitFor(() => expect(v.names()).toContain("new.txt"));
        release();
        await new Promise((resolve) => setTimeout(resolve, 50));
        expect(v.names()).toContain("new.txt");
    });

    it("lets go of a second watch of a folder that was closed and opened again while the first was pending", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        const resolvers: Array<(id: string) => void> = [];
        const pending = () => new Promise<{ watch_id: string }>((resolve) => resolvers.push((id) => resolve({ watch_id: id })));
        h.rpc.FsWatchCommand.mockImplementationOnce(pending).mockImplementationOnce(pending);
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(resolvers).toHaveLength(1));
        fireEvent.click(twisty(v, "Close src"));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(resolvers).toHaveLength(2));
        resolvers[0]("w-first");
        await new Promise((resolve) => setTimeout(resolve, 20));
        resolvers[1]("w-second");
        await waitFor(() => expect(h.rpc.FsUnwatchCommand).toHaveBeenCalledWith(expect.anything(), { watch_id: "w-second" }));
        expect(h.rpc.FsUnwatchCommand).not.toHaveBeenCalledWith(expect.anything(), { watch_id: "w-first" });
    });
});

describe("the Files pane: tree view, rows that share a label or a name with another folder's", () => {
    const SRC = `${HOME}\\src`;
    const LIB = `${SRC}\\lib`;
    const twisty = (v: ReturnType<typeof mount>, label: string) => v.container.querySelector(`[aria-label="${label}"]`) as HTMLElement;
    const rowOf = (v: ReturnType<typeof mount>, name: string) => v.container.querySelector(`.files-row[data-name="${name}"]`) as HTMLElement;

    beforeEach(() => {
        tabs.opened = [];
        h.state.dirs.set(HOME, [f("b.txt"), d("src"), d("lib"), f("a2.md")]);
        h.state.dirs.set(SRC, [f("main.rs"), d("lib")]);
        h.state.dirs.set(LIB, [f("util.ts")]);
        h.state.dirs.set(`${HOME}\\lib`, [f("top.ts")]);
    });

    it("copies a folder and the rows opened inside it as the folder alone", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        fireEvent.keyDown(v.list(), { key: "a", ctrlKey: true });
        fireEvent.keyDown(v.list(), { key: "c", ctrlKey: true });
        // Not `src\\main.rs` besides `src`: pasted, each would land under its own name, and main.rs would be twice in the destination.
        expect(clipboard()).toEqual({ kind: "copy", paths: [`${HOME}\\lib`, SRC, `${HOME}\\a2.md`, `${HOME}\\b.txt`] });
        fireEvent.keyDown(v.list(), { key: "x", ctrlKey: true });
        expect(clipboard()?.paths).toEqual([`${HOME}\\lib`, SRC, `${HOME}\\a2.md`, `${HOME}\\b.txt`]);
    });

    it("acts on the folder from the menu of a row opened in it, when both are selected", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        // Both rows selected: the menu of the inner one acts on the selection, which is the folder.
        v.model.setSelection({ names: new Set(["src", "src/main.rs"]), focus: "src/main.rs", anchor: "src" });
        const entry = v.model.entries().find((e) => e.name === "src/main.rs")!;
        const menu = buildRowMenu(v.model, entry, { openEntry: () => {}, openWithDefaultApp: () => {}, openInNewTab: () => {}, copyPaths: () => {}, askDeletePermanently: () => {} });
        (menu.find((i) => i.type === "action" && i.label === "Copy") as { onSelect: () => void }).onSelect();
        expect(clipboard()).toEqual({ kind: "copy", paths: [SRC] });
    });

    it("keeps a row opened in a selected folder when the folder itself is not selected", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        fireEvent.click(rowOf(v, "src/main.rs"));
        fireEvent.keyDown(v.list(), { key: "c", ctrlKey: true });
        expect(clipboard()).toEqual({ kind: "copy", paths: [`${SRC}\\main.rs`] });
    });

    it("drags a folder and the rows opened inside it as the folder alone", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        fireEvent.keyDown(v.list(), { key: "a", ctrlKey: true });
        const data = new Map<string, string>();
        const dt = { setData: (k: string, val: string) => data.set(k, val), effectAllowed: "" };
        fireEvent.dragStart(rowOf(v, "src"), { dataTransfer: dt });
        expect(JSON.parse(data.get(PATHS_MIME)!)).toEqual([`${HOME}\\lib`, SRC, `${HOME}\\a2.md`, `${HOME}\\b.txt`]);
    });

    it("opens the folder a middle-click is on in a new tab, not another of the same label", async () => {
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(v.names()).toContain("main.rs"));
        // src\lib shows as `lib`, as the folder `lib` of the shown folder does.
        fireEvent(rowOf(v, "src/lib"), new MouseEvent("auxclick", { bubbles: true, button: 1 }));
        await waitFor(() => expect(tabs.opened).toEqual([["b1", LIB]]));
        fireEvent(rowOf(v, "lib"), new MouseEvent("auxclick", { bubbles: true, button: 1 }));
        await waitFor(() => expect(tabs.opened).toEqual([["b1", LIB], ["b1", `${HOME}\\lib`]]));
    });
});

describe("the Files pane: tree view, a watch asked before the pane went elsewhere", () => {
    const OTHER = "C:\\Users\\b";
    const twisty = (v: ReturnType<typeof mount>, label: string) => v.container.querySelector(`[aria-label="${label}"]`) as HTMLElement;

    it("lets go of the old folder's watch when a folder of the same name was opened in the new one", async () => {
        h.state.dirs.set(OTHER, [d("src")]);
        h.state.dirs.set(`${OTHER}\\src`, [f("x.rs")]);
        const v = mount({ "files:tree": true });
        await waitFor(() => expect(v.names()).toHaveLength(4));
        const resolvers: Array<(id: string) => void> = [];
        const pending = () => new Promise<{ watch_id: string }>((resolve) => resolvers.push((id) => resolve({ watch_id: id })));
        // The watches asked for, in order: src here (held back), the other folder itself, then its src (held back).
        h.rpc.FsWatchCommand.mockImplementationOnce(pending)
            .mockImplementationOnce(async () => ({ watch_id: "w-pane" }))
            .mockImplementationOnce(pending);
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(resolvers).toHaveLength(1));
        await v.model.navigate(OTHER);
        await waitFor(() => expect(v.names()).toEqual(["src"]));
        fireEvent.click(twisty(v, "Open src"));
        await waitFor(() => expect(resolvers).toHaveLength(2));
        // The first answer is for C:\\Users\\a\\src: it must not take the place of the watch of C:\\Users\\b\\src.
        resolvers[0]("w-old");
        await waitFor(() => expect(h.rpc.FsUnwatchCommand).toHaveBeenCalledWith(expect.anything(), { watch_id: "w-old" }));
        resolvers[1]("w-new");
        await new Promise((resolve) => setTimeout(resolve, 30));
        expect(h.rpc.FsUnwatchCommand).not.toHaveBeenCalledWith(expect.anything(), { watch_id: "w-new" });
        // And it is the one kept: a change in the folder reaches it, and closing the folder lets it go.
        fireEvent.click(twisty(v, "Close src"));
        await waitFor(() => expect(h.rpc.FsUnwatchCommand).toHaveBeenCalledWith(expect.anything(), { watch_id: "w-new" }));
    });
});

describe("the Files pane: find in subfolders", () => {
    const SRC = `${HOME}\\src`;
    const LIB = `${SRC}\\lib`;
    const where = (v: ReturnType<typeof mount>) => [...v.container.querySelectorAll(".files-rows .files-where")].map((n) => n.textContent);
    const status = (v: ReturnType<typeof mount>) => v.container.querySelector(".files-status")?.textContent ?? "";

    beforeEach(() => {
        h.state.dirs.set(SRC, [f("main.rs"), d("lib")]);
        h.state.dirs.set(LIB, [f("util.ts")]);
    });

    it("shows what matches in the folders under the shown one, with the folder after each name", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        v.model.toggleDeep();
        v.model.setFilter("util");
        await waitFor(() => expect(v.names()).toEqual(["util.ts"]));
        expect(where(v)).toEqual(["src/lib"]);
        // The folder is whole in its tooltip, however little of it the row has room for.
        expect(v.container.querySelector(".files-rows .files-where")?.getAttribute("data-hover-tip")).toBe("src/lib");
        expect(v.model.pathOf("src/lib/util.ts")).toBe(`${LIB}\\util.ts`);
        // Folders and files both match, best first.
        v.model.setFilter("lib");
        await waitFor(() => expect(v.names()).toContain("lib"));
        // Clearing what was typed brings the folder back.
        v.model.setFilter("");
        await waitFor(() => expect(v.names()).toEqual(["src", "a2.md", "a10.md", "b.txt"]));
    });

    it("is the plain filter of the shown folder while it is off", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        v.model.setFilter("util");
        await waitFor(() => expect(v.names()).toEqual([]));
        v.model.setFilter("b.");
        await waitFor(() => expect(v.names()).toEqual(["b.txt"]));
        expect(where(v)).toEqual([]);
    });

    it("works on a found row by its real path", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        v.model.toggleDeep();
        v.model.setFilter("util");
        await waitFor(() => expect(v.names()).toEqual(["util.ts"]));
        await v.model.rename("src/lib/util.ts", "tools.ts");
        expect(h.rpc.FsRenameCommand).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ path: `${LIB}\\util.ts`, new_name: "tools.ts" }));
    });

    it("is turned on from the filter box, and turns off when another folder is shown", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        fireEvent.keyDown(v.list(), { key: "/" });
        const button = await waitFor(() => {
            const b = v.container.querySelector('[aria-label="Search subfolders too"]') as HTMLElement | null;
            expect(b).not.toBeNull();
            return b!;
        });
        // A real press goes pointerdown first: it must not count as a press outside the box and hide it.
        fireEvent.pointerDown(button);
        expect(v.container.querySelector(".files-filter-input")).not.toBeNull();
        fireEvent.click(button);
        await waitFor(() => expect(v.container.querySelector(".files-filter-input")?.getAttribute("placeholder")).toBe("Find in this folder and its subfolders"));
        await v.model.navigate(SRC);
        await waitFor(() => expect(v.names()).toEqual(["lib", "main.rs"]));
        expect(v.model.deepMode()).toBe(false);
    });

    it("says it isn't available on a host", async () => {
        const v = mount({ connection: "user@box" });
        await waitFor(() => expect(v.container.querySelector(".files-status")).not.toBeNull());
        v.model.toggleDeep();
        expect(status(v)).toContain("isn't available");
        expect(v.model.deepMode()).toBe(false);
    });

    it("indexes hidden folders once hidden files are turned on, though the setting is saved a moment later", async () => {
        h.state.dirs.set(HOME, [d(".cache", { hidden: true }), d("src")]);
        h.state.dirs.set(`${HOME}\\.cache`, [f("secret.ts")]);
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["src"]));
        v.model.toggleDeep();
        v.model.setFilter("secret");
        await new Promise((r) => setTimeout(r, 300));
        expect(v.names()).toEqual([]);
        // Saving the setting takes a round trip: the find must not read the old one in the meantime.
        const save = v.ctx.setMeta;
        (v.ctx as { setMeta: typeof save }).setMeta = async (patch) => {
            await new Promise((r) => setTimeout(r, 40));
            await save(patch);
        };
        v.model.toggleHidden();
        await waitFor(() => expect(v.names()).toEqual(["secret.ts"]));
    });

    it("leaves out a hidden folder's files unless hidden files are shown", async () => {
        h.state.dirs.set(HOME, [d(".cache", { hidden: true }), d("src")]);
        h.state.dirs.set(`${HOME}\\.cache`, [f("secret.ts")]);
        const v = mount();
        await waitFor(() => expect(v.names()).toEqual(["src"]));
        v.model.toggleDeep();
        v.model.setFilter("secret");
        await waitFor(() => expect(h.rpc.FsListCommand.mock.calls.some((c) => (c[1] as { path: string }).path === SRC)).toBe(true));
        await new Promise((r) => setTimeout(r, 300));
        expect(v.names()).toEqual([]);
        expect(h.rpc.FsListCommand.mock.calls.some((c) => (c[1] as { path: string }).path === `${HOME}\\.cache`)).toBe(false);
    });
});

describe("the Files pane: columns view", () => {
    const SRC = `${HOME}\\src`;
    const LIB = `${SRC}\\lib`;
    const columns = (v: ReturnType<typeof mount>) => [...v.container.querySelectorAll(".files-column")] as HTMLElement[];
    const labels = (v: ReturnType<typeof mount>, i: number) => [...(columns(v)[i]?.querySelectorAll(".files-name") ?? [])].map((n) => n.textContent);
    const rowIn = (v: ReturnType<typeof mount>, i: number, label: string) =>
        [...columns(v)[i].querySelectorAll(".files-row")].find((r) => r.querySelector(".files-name")?.textContent === label) as HTMLElement;
    const key = (v: ReturnType<typeof mount>, k: string) => fireEvent.keyDown(v.list(), { key: k });

    beforeEach(() => {
        h.state.dirs.set(SRC, [f("main.rs"), d("lib")]);
        h.state.dirs.set(LIB, [f("util.ts")]);
    });

    it("is chosen from the folder menu, shows the folder as one column, and goes back to the list", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        expect(columns(v)).toHaveLength(0);
        v.model.toggleColumns();
        await waitFor(() => expect(v.meta()["files:view"]).toBe("columns"));
        await waitFor(() => expect(labels(v, 0)).toEqual(["src", "a2.md", "a10.md", "b.txt"]));
        expect(columns(v)).toHaveLength(1);
        // The arrow on a folder; none on a file.
        expect(rowIn(v, 0, "src").querySelector(".files-column-arrow")).not.toBeNull();
        expect(rowIn(v, 0, "b.txt").querySelector(".files-column-arrow")).toBeNull();
        v.model.toggleColumns();
        await waitFor(() => expect(v.meta()["files:view"]).toBeUndefined());
        expect(columns(v)).toHaveLength(0);
        await waitFor(() => expect(v.names()).toHaveLength(4));
    });

    it("shows only the notice, over no column, when a filter matches nothing in the first one, and the chain is back with the filter gone", async () => {
        const v = mount({ "files:view": "columns" });
        await waitFor(() => expect(labels(v, 0)).toHaveLength(4));
        fireEvent.click(rowIn(v, 0, "src"));
        await waitFor(() => expect(labels(v, 1)).toEqual(["lib", "main.rs"]));
        v.model.setFilter("zzz");
        await waitFor(() => expect(columns(v)).toHaveLength(0));
        expect(v.container.querySelector(".files-notice p")?.textContent).toBe("Nothing here matches “zzz”.");
        fireEvent.click(v.getByText("Clear filter"));
        await waitFor(() => expect(columns(v)).toHaveLength(2));
        expect(labels(v, 1)).toEqual(["lib", "main.rs"]);
    });

    it("shows what is in a chosen folder as the next column, and drops it when a file is chosen instead", async () => {
        const v = mount({ "files:view": "columns" });
        await waitFor(() => expect(labels(v, 0)).toHaveLength(4));
        fireEvent.click(rowIn(v, 0, "src"));
        await waitFor(() => expect(labels(v, 1)).toEqual(["lib", "main.rs"]));
        expect(h.rpc.FsWatchCommand).toHaveBeenCalledWith(expect.anything(), { path: SRC, block_id: "b1" });
        fireEvent.click(rowIn(v, 1, "lib"));
        await waitFor(() => expect(labels(v, 2)).toEqual(["util.ts"]));
        expect(columns(v)).toHaveLength(3);
        // A file in the first column ends the chain after it.
        fireEvent.click(rowIn(v, 0, "b.txt"));
        await waitFor(() => expect(columns(v)).toHaveLength(1));
        expect(h.rpc.FsUnwatchCommand).toHaveBeenCalled();
    });

    it("moves with Up and Down inside the column, Right into the next one and Left back out", async () => {
        const v = mount({ "files:view": "columns" });
        await waitFor(() => expect(labels(v, 0)).toHaveLength(4));
        fireEvent.click(rowIn(v, 0, "src"));
        await waitFor(() => expect(labels(v, 1)).toHaveLength(2));
        key(v, "ArrowRight");
        await waitFor(() => expect(v.model.selection().focus).toBe("src/lib"));
        expect(v.model.cols.activeColumn()).toBe(1);
        key(v, "ArrowDown");
        expect(v.model.selection().focus).toBe("src/main.rs");
        key(v, "ArrowUp");
        await waitFor(() => expect(labels(v, 2)).toEqual(["util.ts"]));
        key(v, "ArrowRight");
        await waitFor(() => expect(v.model.selection().focus).toBe("src/lib/util.ts"));
        expect(v.model.cols.activeColumn()).toBe(2);
        key(v, "ArrowLeft");
        expect(v.model.selection().focus).toBe("src/lib");
        key(v, "ArrowLeft");
        expect(v.model.selection().focus).toBe("src");
        await waitFor(() => expect(columns(v)).toHaveLength(2));
        expect(v.model.cols.activeColumn()).toBe(0);
    });

    it("works on a row of a later column by its real path", async () => {
        const v = mount({ "files:view": "columns" });
        await waitFor(() => expect(labels(v, 0)).toHaveLength(4));
        fireEvent.click(rowIn(v, 0, "src"));
        await waitFor(() => expect(labels(v, 1)).toHaveLength(2));
        fireEvent.click(rowIn(v, 1, "main.rs"));
        expect(v.model.selection().names).toEqual(new Set(["src/main.rs"]));
        expect(v.model.pathOf("src/main.rs")).toBe(`${SRC}\\main.rs`);
        await v.model.rename("src/main.rs", "app.rs");
        expect(h.rpc.FsRenameCommand).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ path: `${SRC}\\main.rs`, new_name: "app.rs" }));
    });

    it("starts again from one column when another folder is shown", async () => {
        const v = mount({ "files:view": "columns" });
        await waitFor(() => expect(labels(v, 0)).toHaveLength(4));
        fireEvent.click(rowIn(v, 0, "src"));
        await waitFor(() => expect(columns(v)).toHaveLength(2));
        await v.model.navigate(SRC);
        await waitFor(() => expect(labels(v, 0)).toEqual(["lib", "main.rs"]));
        expect(columns(v)).toHaveLength(1);
        expect(v.model.cols.activeColumn()).toBe(0);
    });

    it("keeps the grid and the tree out of it: choosing either leaves the columns", async () => {
        const v = mount({ "files:view": "columns" });
        await waitFor(() => expect(labels(v, 0)).toHaveLength(4));
        fireEvent.click(rowIn(v, 0, "src"));
        await waitFor(() => expect(columns(v)).toHaveLength(2));
        v.model.toggleTree();
        await waitFor(() => expect(v.meta()["files:tree"]).toBe(true));
        expect(v.meta()["files:view"]).toBeUndefined();
        expect(columns(v)).toHaveLength(0);
        await waitFor(() => expect(v.names()).toEqual(["src", "a2.md", "a10.md", "b.txt"]));
    });
});

describe("the Files pane: Places recents", () => {
    it("records a folder the person opened, not the one the pane came back to, nor one reached by Back", async () => {
        const v = mount();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        // The folder the pane started in is not a recent.
        expect(recentPlaces()).toEqual([]);
        fireEvent.dblClick(v.row("src"));
        await waitFor(() => expect(v.names()).toEqual(["main.rs"]));
        await waitFor(() => expect(recentPlaces().map((p) => p.path)).toEqual([`${HOME}\\src`]));
        v.model.goBack();
        await waitFor(() => expect(v.names()).toHaveLength(4));
        expect(recentPlaces().map((p) => p.path)).toEqual([`${HOME}\\src`]);
    });
});

describe("the Files pane: a link's folder and entry (deep-link focus step 8, F9)", () => {
    it("claims nothing: the entry is selected and shown, the list is the pane's default focus, and a key leaves it so", async () => {
        // A link's path is written with forward slashes.
        h.state.dirs.set("C:/work", [f("a1.md"), f("a2.md"), d("src")]);
        const read = parseLink(`agentmux://files/${encodeURIComponent("C:/work")}?select=a2.md`);
        if (read.ok === false) throw new Error(read.code);
        const p = planDestination(read.link);
        if (isPlanProblem(p)) throw new Error(p.text);
        expect(p.view).toBe("files");
        expect(p.focusMeta["deeplink:claim"]).toBeUndefined();

        const v = mount(p.meta);
        await waitFor(() => expect([...v.model.selection().names]).toEqual(["a2.md"]));
        expect(v.row("a2.md").getAttribute("aria-selected")).toBe("true");
        // The pane focused as the focus manager does: no claim holds it, the view's own target (the list) takes it.
        expect(focusHeldPlace("b1")).toBe(false);
        v.model.focusList!();
        expect(document.activeElement).toBe(v.list());
        expect([...v.model.selection().names]).toEqual(["a2.md"]);

        // A key press changes nothing about the pane's default: focused again, the list still takes it.
        document.dispatchEvent(new KeyboardEvent("keydown"));
        (document.activeElement as HTMLElement).blur();
        v.model.focusList!();
        expect(document.activeElement).toBe(v.list());
    });
});

describe("the Files pane in AgentMux Web", () => {
    afterEach(() => delete (window as unknown as { api?: unknown }).api);
    const labels = (items: { type?: string; label?: string }[]) => items.map((i) => i.label ?? "");

    it("offers nothing that would act on srv's machine, and says so when a file only an app could open is opened", async () => {
        (window as unknown as { api: unknown }).api = { getHostCaps: () => NO_HOST_CAPS };
        h.state.dirs.set(HOME, [f("setup.exe")]);
        const v = mount();
        await waitFor(() => expect(v.names()).toContain("setup.exe"));
        const entry = v.model.entries().find((e) => e.name === "setup.exe")!;
        const menu = labels(buildRowMenu(v.model, entry, { openEntry: () => {}, openWithDefaultApp: () => {}, openInNewTab: () => {}, copyPaths: () => {}, askDeletePermanently: () => {} }));
        expect(menu).not.toContain("Open with default app");
        expect(menu.some((l) => /^(Reveal in|Open Containing Folder)/.test(l))).toBe(false);
        // Deleting is srv's own and stays.
        expect(menu.some((l) => /Trash|Recycle/.test(l))).toBe(true);
        fireEvent.dblClick(v.row("setup.exe"));
        await waitFor(() => expect(v.container.textContent).toContain("Opening a file with its app needs the AgentMux desktop app."));
    });
});
