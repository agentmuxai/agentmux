// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the Factory pane offers and opens on: cards of the factories only (a board with a factory record) and the templates,
 * or the factory the saved `factory:board` names, when it is one. An already-open pane follows a later open that names
 * another factory, closes the step being edited, and drops the previous one's ledger (and its Undo) at once.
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

import { CARDS_REREAD_MS, create } from "./factory-instance";
import { MAKE_GUARD_MS } from "./factory-templates";

afterEach(() => {
    cleanup();
    vi.useRealTimers();
});

beforeEach(() => {
    localStorage.clear();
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

function mount(board?: string, visible: "active" | "dormant" = "active") {
    let api!: { view: ReturnType<typeof render>; setBoard: (board: string) => void; setShown: (shown: "active" | "dormant") => void };
    const dispose = createRoot((dispose) => {
        const [visibility, setShown] = createSignal(visible);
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
    const all = (selector: string) => [...api.view.container.querySelectorAll(selector)] as HTMLElement[];
    /** The factory whose page is shown, by name; undefined on the cards. */
    const shown = () => q(".factory-bar__name")?.textContent;
    /** The factories on the cards, by name. */
    const offered = () => all('section[aria-label="My factories"] .ui-card-title').map((e) => e.textContent);
    const button = (words: string) => all("button").find((b) => b.textContent?.includes(words));
    const card = (title: string) => all(".ui-card").find((c) => c.querySelector(".ui-card-title")?.textContent === title);
    const tab = (name: string) => fireEvent.click(all(".ui-tab").find((e) => e.textContent === name)!);
    return { ...api, dispose, q, shown, offered, button, card, tab };
}

describe("the factories the pane offers", () => {
    it("lists only boards with a factory record, on cards, when nothing is saved", async () => {
        world.factories = new Set(["alpha"]);
        const pane = mount();
        try {
            await vi.waitFor(() => expect(pane.offered()).toEqual(["Alpha"]));
            expect(pane.shown()).toBeUndefined();
        } finally {
            pane.dispose();
        }
    });

    it("shows what a factory is and the templates when there is none", async () => {
        world.factories = new Set();
        const pane = mount();
        try {
            await vi.waitFor(() => expect(pane.card("Software factory")).toBeTruthy());
            expect(pane.view.container.textContent).toContain("A factory is a set path");
            expect(pane.offered()).toEqual([]);
            expect(pane.shown()).toBeUndefined();
        } finally {
            pane.dispose();
        }
    });

    it("shows the cards for a saved plain board, or an archived one", async () => {
        world.boards.push({ slug: "gone", name: "Gone", archived: true });
        world.factories.add("gone");
        for (const saved of ["main", "gone"]) {
            const pane = mount(saved);
            try {
                await vi.waitFor(() => expect(pane.offered()).toEqual(["Alpha", "Beta"]));
                expect(pane.shown()).toBeUndefined();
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
            await vi.waitFor(() => expect(pane.offered()).toEqual(["Beta"]));
        } finally {
            pane.dispose();
        }
    });

    it("draws the factory's own checkpoints, and the built-in ones only where its plan cannot be read", async () => {
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.button("Draft read")).toBeTruthy());
            expect(pane.button("Spec approval")).toBeUndefined();
            pane.setBoard("beta");
            await vi.waitFor(() => expect(pane.button("Spec approval")).toBeTruthy());
            expect(pane.button("Draft read")).toBeUndefined();
        } finally {
            pane.dispose();
        }
    });

    it("goes back to the cards when an undo archives the factory shown", async () => {
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.shown()).toBe("Alpha"));
            pane.tab("History");
            const undo = () => pane.q(".factory-ledger button") as HTMLButtonElement | null;
            await vi.waitFor(() => expect(undo()).toBeTruthy());
            fireEvent.click(undo()!);
            await vi.waitFor(() => expect(pane.offered()).toEqual(["Beta"]));
            expect(pane.shown()).toBeUndefined();
        } finally {
            pane.dispose();
        }
    });
});

describe("an already-open Factory pane", () => {
    it("switches to the factory a later open names, and closes the step being edited", async () => {
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.button("Draft read")).toBeTruthy());
            fireEvent.click(pane.button("Draft read")!);
            expect(pane.q(".factory-editor")).toBeTruthy();
            pane.setBoard("beta");
            await vi.waitFor(() => expect(pane.shown()).toBe("Beta"));
            expect(pane.q(".factory-editor")).toBeNull();
        } finally {
            pane.dispose();
        }
    });

    it("reads the factories again for one it does not know yet", async () => {
        world.factories = new Set(["alpha"]);
        const pane = mount();
        try {
            await vi.waitFor(() => expect(pane.offered()).toEqual(["Alpha"]));
            world.boards.push({ slug: "fresh", name: "Fresh" });
            world.factories.add("fresh");
            pane.setBoard("fresh");
            await vi.waitFor(() => expect(pane.shown()).toBe("Fresh"));
        } finally {
            pane.dispose();
        }
    });

    it("drops the previous factory's ledger (and its Undo) the moment it switches", async () => {
        world.silentAfterFirst = new Set(["beta"]);
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.shown()).toBe("Alpha"));
            pane.tab("History");
            await vi.waitFor(() => expect(pane.q(".factory-ledger button")).toBeTruthy());
            pane.setBoard("beta");
            await vi.waitFor(() => expect(pane.shown()).toBe("Beta"));
            pane.tab("History");
            expect(pane.q(".factory-ledger button")).toBeNull();
        } finally {
            pane.dispose();
        }
    });
});

describe("when the boards are read", () => {
    const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
    const moveQueue = () => {
        for (let i = 0; i < 10; i++) for (const run of world.queueMoved) run();
    };

    it("is not on the work queue's events while a factory is open, however many", async () => {
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.shown()).toBe("Alpha"));
            const before = world.lists;
            expect(world.queueMoved.size).toBeGreaterThan(0);
            vi.useFakeTimers();
            moveQueue();
            await vi.advanceTimersByTimeAsync(CARDS_REREAD_MS * 2);
            expect(world.lists).toBe(before);
        } finally {
            pane.dispose();
        }
    });

    it("is also with a factory open while the Work tab shows, which lists every factory", async () => {
        const pane = mount("alpha");
        try {
            await vi.waitFor(() => expect(pane.shown()).toBe("Alpha"));
            pane.tab("Work");
            const before = world.lists;
            vi.useFakeTimers();
            moveQueue();
            await vi.advanceTimersByTimeAsync(CARDS_REREAD_MS * 2);
            expect(world.lists).toBeGreaterThan(before);
        } finally {
            pane.dispose();
        }
    });

    it("is once, after a wait, for many events on the cards, so a factory just made turns up", async () => {
        const pane = mount();
        try {
            await vi.waitFor(() => expect(pane.offered()).toEqual(["Alpha", "Beta"]));
            const before = world.lists;
            world.boards.push({ slug: "fresh", name: "Fresh" });
            world.factories.add("fresh");
            vi.useFakeTimers();
            moveQueue();
            expect(world.lists).toBe(before);
            await vi.advanceTimersByTimeAsync(CARDS_REREAD_MS);
            expect(world.lists).toBe(before + 1);
            expect(pane.offered()).toEqual(["Alpha", "Beta", "Fresh"]);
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
            expect(pane.shown()).toBeUndefined();
            pane.setShown("active");
            await vi.waitFor(() => expect(pane.offered()).toEqual(["Alpha", "Beta"]));
            expect(world.lists).toBe(1);
            // A factory made elsewhere while the pane was away is there when it returns.
            pane.setShown("dormant");
            world.boards.push({ slug: "fresh", name: "Fresh" });
            world.factories.add("fresh");
            await settle();
            expect(world.lists).toBe(1);
            pane.setShown("active");
            await vi.waitFor(() => expect(pane.shown()).toBe("Fresh"));
            expect(world.lists).toBe(2);
        } finally {
            pane.dispose();
        }
    });
});

describe("the factory's Kanban board", () => {
    const link = (pane: ReturnType<typeof mount>) => pane.q(".factory-bar .factory-board-link") as HTMLButtonElement | null;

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

    it("is in a narrow pane too", async () => {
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
            expect(link(pane)).toBeTruthy();
        } finally {
            pane.dispose();
            globalThis.ResizeObserver = real;
        }
    });

    it("says an archived or deleted board is, opens nothing, and goes back to the cards", async () => {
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
                await vi.waitFor(() => expect(pane.offered()).toEqual(["Beta"]));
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

    it("is linked on the page of a factory just made", async () => {
        world.factories = new Set();
        const pane = mount();
        try {
            await vi.waitFor(() => expect(pane.card("Software factory")).toBeTruthy());
            fireEvent.click(pane.card("Software factory")!.querySelector("button") ?? pane.card("Software factory")!);
            expect(pane.view.container.textContent).toContain("Create also makes a Kanban board for this factory");
            const now = Date.now();
            const clock = vi.spyOn(Date, "now").mockReturnValue(now + MAKE_GUARD_MS);
            fireEvent.click([...pane.view.container.querySelectorAll("button")].find((b) => b.textContent === "Create this factory")!);
            clock.mockRestore();
            await vi.waitFor(() => expect(link(pane)?.textContent).toBe("Open Kanban board “Software factory”"));
            expect(pane.q(".factory-created-note")?.textContent).toContain("Made a board");
            fireEvent.click(link(pane)!);
            await vi.waitFor(() => expect(world.opened).toEqual(["made"]));
        } finally {
            pane.dispose();
        }
    });
});
