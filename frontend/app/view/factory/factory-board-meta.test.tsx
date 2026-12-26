// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the Factory pane offers and opens on: factories only (a board with a factory record), the saved `factory:board` when it
 * is one, and only the templates when there is none. An already-open pane follows a later open that names another factory,
 * clears the selection, and drops the previous one's ledger (and its Undo) at once.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const world = vi.hoisted(() => ({
    boards: [] as { id?: string; slug: string; name: string; archived?: boolean; default?: boolean }[],
    /** The boards with a factory record. */
    factories: new Set<string>(),
    /** Boards whose ledger read fails. */
    broken: new Set<string>(),
    /** Boards whose ledger is answered once (the listing) and then never. */
    silentAfterFirst: new Set<string>(),
    asked: new Map<string, number>(),
    lists: 0,
    queueMoved: new Set<() => void>(),
    /** What the board link asked for: the boards it opened, and its own reads. */
    opened: [] as string[],
    lookups: [] as { board?: string; since?: number }[],
    lookupFails: false,
}));

vi.mock("@/app/deeplinks/open-view", () => ({
    openKanbanBoard: async (board: string) => void world.opened.push(board),
}));

vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, run: () => void) => {
        if (event === "workqueue:changed") world.queueMoved.add(run);
        return () => world.queueMoved.delete(run);
    },
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        KanbanListCommand: (_client: unknown, req: { board?: string; since?: number; boards_only?: boolean }) => {
            const answer = { default_board: "main", boards: world.boards.map((b) => ({ ...b, id: b.id ?? `id-${b.slug}` })) };
            // The board link's read names "all"; the factory list's names nothing.
            if (req.board) {
                world.lookups.push(req);
                return world.lookupFails ? Promise.reject(new Error("offline")) : Promise.resolve(answer);
            }
            // The factory list wants the boards and no task.
            if (!req.boards_only) return Promise.reject(new Error("a whole board was asked for"));
            world.lists++;
            return Promise.resolve(answer);
        },
        FactoryExportCommand: (_client: unknown, req: { board: string }) =>
            req.board === "beta"
                ? Promise.reject(new Error("unreadable"))
                : Promise.resolve({
                      board: { id: req.board, slug: req.board, name: req.board },
                      plan: { gates: [{ id: "draft-read", after: "progress", label: "Draft read" }] },
                      rev: 1,
                  }),
        FactoryLedgerCommand: (_client: unknown, req: { board: string }) => {
            const times = (world.asked.get(req.board) ?? 0) + 1;
            world.asked.set(req.board, times);
            if (world.broken.has(req.board)) return Promise.reject(new Error("no"));
            if (world.silentAfterFirst.has(req.board) && times > 1) return new Promise(() => undefined);
            const factory = world.factories.has(req.board) ? { template: "software", version: 1, rev: 1 } : null;
            return Promise.resolve({
                board: { id: req.board, slug: req.board, name: req.board },
                factory,
                changes: factory
                    ? [{ id: "c1", actor: "builder", actor_kind: "agent", at: 1_700_000_000_000, kind: "create", summary: `${req.board} made`, undone: false, undoable: true }]
                    : [],
            });
        },
        FactoryUndoCommand: (_client: unknown, req: { board: string }) => {
            world.factories.delete(req.board);
            world.boards = world.boards.map((b) => (b.slug === req.board ? { ...b, archived: true } : b));
            return Promise.resolve({ ok: true, change_set: "c1", restored: [], summary: `${req.board} undone`, archived: true });
        },
        FactoryCreateCommand: () => {
            world.boards.push({ slug: "made", name: "Software factory" });
            world.factories.add("made");
            return Promise.resolve({ board: { id: "id-made", slug: "made", name: "Software factory" }, summary: "Made a board" });
        },
        FactoryTemplatesCommand: () =>
            Promise.resolve({
                templates: [{ id: "software", type: "Software", name: "Software factory", purpose: "Ship.", version: 1, source: "builtin", preview: false, stages: [], gate_count: 1, staffing: [] }],
            }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";

import { create } from "./factory-instance";
import { MAKE_GUARD_MS } from "./factory-templates";

afterEach(() => cleanup());

beforeEach(() => {
    world.boards = [
        { slug: "main", name: "Main", default: true },
        { slug: "alpha", name: "Alpha" },
        { slug: "beta", name: "Beta" },
    ];
    world.factories = new Set(["alpha", "beta"]);
    world.broken = new Set();
    world.silentAfterFirst = new Set();
    world.asked = new Map();
    world.lists = 0;
    world.queueMoved = new Set();
    world.opened = [];
    world.lookups = [];
    world.lookupFails = false;
});

if (typeof globalThis.ResizeObserver === "undefined") {
    globalThis.ResizeObserver = class {
        observe(): void {}
        unobserve(): void {}
        disconnect(): void {}
    } as unknown as typeof ResizeObserver;
}

function mount(board?: string, shown: "active" | "dormant" = "active") {
    let api!: { view: ReturnType<typeof render>; setBoard: (board: string) => void; setShown: (shown: "active" | "dormant") => void };
    const dispose = createRoot((dispose) => {
        const [visibility, setShown] = createSignal(shown);
        const [meta, setMeta] = createSignal<Record<string, unknown>>({ view: "factory", ...(board ? { "factory:board": board } : {}) });
        const ctx = {
            blockId: "factory-1",
            meta,
            setMeta: async (patch: Record<string, unknown>) => {
                setMeta((current) => ({ ...current, ...patch }));
            },
            isFocused: () => true,
            visibility,
        } as PaneTabHostContext;
        const inst = create(ctx);
        const View = inst.component;
        const view = render(() => <View ctx={ctx} />);
        api = { view, setShown, setBoard: (next) => setMeta((current) => ({ ...current, "factory:board": next })) };
        return dispose;
    });
    const q = (selector: string) => api.view.container.querySelector(selector);
    const select = () => q("select") as HTMLSelectElement | null;
    const offered = () => [...(select()?.options ?? [])].map((o) => o.value);
    return { ...api, dispose, q, select, offered };
}

describe("the factories the pane offers", () => {
    it("lists only boards with a factory record, and opens on the first when nothing is saved", async () => {
        world.factories = new Set(["alpha"]);
        const pane = mount();
        try {
            await vi.waitFor(() => expect(pane.select()?.value).toBe("alpha"));
            expect(pane.offered()).toEqual(["alpha"]);
        } finally {
            pane.dispose();
        }
    });

    it("shows only what a factory is and the templates when there is none", async () => {
        world.factories = new Set();
        const pane = mount();
        try {
            await vi.waitFor(() => expect(pane.q(".factory-template-option")).toBeTruthy());
            expect(pane.view.container.textContent).toContain("A factory is a set path");
            expect(pane.select()).toBeNull();
            expect(pane.q(".factory-graph")).toBeNull();
            expect(pane.q(".factory-zoom")).toBeNull();
            expect(pane.q(".factory-toolbar")).toBeNull();
        } finally {
            pane.dispose();
        }
    });

    it("counts a saved plain board, or an archived one, as nothing saved", async () => {
        world.boards.push({ slug: "gone", name: "Gone", archived: true });
        world.factories.add("gone");
        for (const saved of ["main", "gone"]) {
            const pane = mount(saved);
            try {
                await vi.waitFor(() => expect(pane.select()?.value).toBe("alpha"));
                expect(pane.offered()).toEqual(["alpha", "beta"]);
            } finally {
                pane.dispose();
                cleanup();
            }
        }
    });

    it("leaves out a board whose ledger cannot be read", async () => {
        world.broken = new Set(["alpha"]);
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.select()?.value).toBe("beta"));
            expect(pane.offered()).toEqual(["beta"]);
        } finally {
            pane.dispose();
        }
    });

    it("draws the factory's own checkpoints, and the built-in ones only where its plan cannot be read", async () => {
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.q("[data-factory-gate='draft-read']")).toBeTruthy());
            expect(pane.q("[data-factory-gate='spec-approval']")).toBeNull();
            pane.setBoard("beta");
            await vi.waitFor(() => expect(pane.q("[data-factory-gate='spec-approval']")).toBeTruthy());
            expect(pane.q("[data-factory-gate='draft-read']")).toBeNull();
        } finally {
            pane.dispose();
        }
    });

    it("lands on another factory when an undo archives the one shown, and on the templates after the last", async () => {
        const pane = mount("alpha");
        try {
            const undo = () => pane.q(".factory-ledger button") as HTMLButtonElement | null;
            await vi.waitFor(() => expect(undo()).toBeTruthy());
            fireEvent.click(undo()!);
            await vi.waitFor(() => expect(pane.select()?.value).toBe("beta"));
            expect(pane.offered()).toEqual(["beta"]);
            await vi.waitFor(() => expect(pane.q(".factory-ledger")?.textContent).toContain("beta made"));
            fireEvent.click(undo()!);
            await vi.waitFor(() => expect(pane.q(".factory-template-option")).toBeTruthy());
            expect(pane.select()).toBeNull();
            expect(pane.q(".factory-graph")).toBeNull();
        } finally {
            pane.dispose();
        }
    });
});

describe("an already-open Factory pane", () => {
    it("switches to the factory a later open names, and clears the selection", async () => {
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.q("[data-factory-gate]")).toBeTruthy());
            fireEvent.click(pane.q("[data-factory-gate]")!);
            expect(pane.q(".factory-detail")).toBeTruthy();
            pane.setBoard("beta");
            expect(pane.select()?.value).toBe("beta");
            expect(pane.q(".factory-detail")).toBeNull();
        } finally {
            pane.dispose();
        }
    });

    it("reads the factories again for one it does not know yet", async () => {
        world.factories = new Set(["alpha"]);
        const pane = mount();
        try {
            await vi.waitFor(() => expect(pane.select()?.value).toBe("alpha"));
            world.boards.push({ slug: "fresh", name: "Fresh" });
            world.factories.add("fresh");
            pane.setBoard("fresh");
            await vi.waitFor(() => expect(pane.select()?.value).toBe("fresh"));
            expect(pane.offered()).toEqual(["alpha", "fresh"]);
        } finally {
            pane.dispose();
        }
    });

    it("drops the previous factory's ledger (and its Undo) the moment it switches", async () => {
        world.silentAfterFirst = new Set(["beta"]);
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.q(".factory-ledger")?.textContent).toContain("alpha made"));
            expect(pane.q(".factory-ledger button")).toBeTruthy();
            pane.setBoard("beta");
            expect(pane.select()?.value).toBe("beta");
            expect(pane.q(".factory-ledger")).toBeNull();
        } finally {
            pane.dispose();
        }
    });
});

describe("when the boards are read", () => {
    const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

    it("is not on the work queue's events, however many", async () => {
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.select()?.value).toBe("alpha"));
            const before = world.lists;
            expect(world.queueMoved.size).toBeGreaterThan(0);
            for (let i = 0; i < 10; i++) for (const run of world.queueMoved) run();
            await settle();
            expect(world.lists).toBe(before);
        } finally {
            pane.dispose();
        }
    });

    it("is never while the pane is not in front, and again each time it comes back", async () => {
        const pane = mount(undefined, "dormant");
        try {
            pane.setBoard("fresh");
            await settle();
            expect(world.lists).toBe(0);
            expect(pane.select()).toBeNull();
            pane.setShown("active");
            await vi.waitFor(() => expect(pane.select()?.value).toBe("alpha"));
            expect(world.lists).toBe(1);
            // A factory made elsewhere while the pane was away is there when it returns.
            pane.setShown("dormant");
            world.boards.push({ slug: "fresh", name: "Fresh" });
            world.factories.add("fresh");
            await settle();
            expect(world.lists).toBe(1);
            pane.setShown("active");
            await vi.waitFor(() => expect(pane.select()?.value).toBe("fresh"));
            expect(world.lists).toBe(2);
        } finally {
            pane.dispose();
        }
    });
});

describe("the factory's Kanban board", () => {
    const link = (pane: ReturnType<typeof mount>) => pane.q(".factory-toolbar .factory-board-link") as HTMLButtonElement | null;

    it("is linked by name, and the link opens that board", async () => {
        const pane = mount("beta");
        try {
            await vi.waitFor(() => expect(link(pane)?.textContent).toBe("Open Kanban board “Beta”"));
            fireEvent.click(link(pane)!);
            await vi.waitFor(() => expect(world.opened).toEqual(["beta"]));
            // Every board and no tasks: only what changed since the click.
            expect(world.lookups).toEqual([{ board: "all", since: expect.any(Number) }]);
            expect(pane.q(".factory-created-note")).toBeNull();
        } finally {
            pane.dispose();
        }
    });

    it("is in a narrow pane too, where the zoom controls are not", async () => {
        const widths: ((entries: { contentRect: { width: number; height: number } }[]) => void)[] = [];
        const real = globalThis.ResizeObserver;
        globalThis.ResizeObserver = class {
            constructor(run: (entries: { contentRect: { width: number; height: number } }[]) => void) {
                widths.push(run);
            }
            observe(): void {}
            unobserve(): void {}
            disconnect(): void {}
        } as unknown as typeof ResizeObserver;
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(link(pane)).toBeTruthy());
            for (const run of widths) run([{ contentRect: { width: 320, height: 600 } }]);
            expect(pane.q(".factory--narrow")).toBeTruthy();
            expect(pane.q(".factory-zoom")).toBeNull();
            expect(link(pane)).toBeTruthy();
        } finally {
            pane.dispose();
            globalThis.ResizeObserver = real;
        }
    });

    it("says an archived or deleted board is, opens nothing, and leaves that factory", async () => {
        const cases = [
            { change: () => (world.boards = world.boards.map((b) => (b.slug === "alpha" ? { ...b, archived: true } : b))), says: "The board “Alpha” is archived, so it was not opened." },
            { change: () => (world.boards = world.boards.filter((b) => b.slug !== "alpha")), says: "The board “Alpha” no longer exists." },
        ];
        const all = world.boards;
        for (const { change, says } of cases) {
            world.boards = all;
            const pane = mount("alpha");
            try {
                await vi.waitFor(() => expect(link(pane)?.textContent).toContain("Alpha"));
                change();
                fireEvent.click(link(pane)!);
                await vi.waitFor(() => expect(pane.q(".factory-created-note")?.textContent).toContain(says));
                await vi.waitFor(() => expect(pane.select()?.value).toBe("beta"));
                expect(world.opened).toEqual([]);
            } finally {
                pane.dispose();
                cleanup();
            }
        }
    });

    it("says so when the boards cannot be read, and opens nothing", async () => {
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(link(pane)).toBeTruthy());
            world.lookupFails = true;
            fireEvent.click(link(pane)!);
            await vi.waitFor(() => expect(pane.q(".factory-created-note")?.textContent).toContain("Could not open the board “Alpha”. Try again."));
            expect(world.opened).toEqual([]);
        } finally {
            pane.dispose();
        }
    });

    it("is linked from the note that says a factory was made", async () => {
        world.factories = new Set();
        const pane = mount();
        try {
            await vi.waitFor(() => expect(pane.q(".factory-template-option")).toBeTruthy());
            fireEvent.click(pane.q(".factory-template-option")!);
            expect(pane.view.container.textContent).toContain("Create also makes a Kanban board for this factory");
            const now = Date.now();
            const clock = vi.spyOn(Date, "now").mockReturnValue(now + MAKE_GUARD_MS);
            fireEvent.click([...pane.view.container.querySelectorAll("button")].find((b) => b.textContent === "Create this factory")!);
            clock.mockRestore();
            const inNote = () => pane.q(".factory-created-note .factory-board-link") as HTMLButtonElement | null;
            await vi.waitFor(() => expect(inNote()?.textContent).toBe("Open Kanban board “Software factory”"));
            fireEvent.click(inNote()!);
            await vi.waitFor(() => expect(world.opened).toEqual(["made"]));
        } finally {
            pane.dispose();
        }
    });
});
