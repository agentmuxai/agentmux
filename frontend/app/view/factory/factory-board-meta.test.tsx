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
    boards: [] as { slug: string; name: string; archived?: boolean; default?: boolean }[],
    /** The boards with a factory record. */
    factories: new Set<string>(),
    /** Boards whose ledger read fails. */
    broken: new Set<string>(),
    /** Boards whose ledger is answered once (the listing) and then never. */
    silentAfterFirst: new Set<string>(),
    asked: new Map<string, number>(),
    lists: 0,
    queueMoved: new Set<() => void>(),
}));

vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, run: () => void) => {
        if (event === "workqueue:changed") world.queueMoved.add(run);
        return () => world.queueMoved.delete(run);
    },
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        KanbanListCommand: () => {
            world.lists++;
            return Promise.resolve({ default_board: "main", boards: world.boards.map((b) => ({ ...b })) });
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
        FactoryTemplatesCommand: () =>
            Promise.resolve({
                templates: [{ id: "software", type: "Software", name: "Software factory", purpose: "Ship.", version: 1, source: "builtin", preview: false, stages: [], gate_count: 1, staffing: [] }],
            }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";

import { create } from "./factory-instance";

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
