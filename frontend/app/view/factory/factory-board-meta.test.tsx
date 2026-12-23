// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An already-open Factory pane follows `factory:board`: a later open that names another board
 * switches the pane to it and clears the stage or gate that was selected — and the previous
 * board's factory ledger (with its Undo buttons) goes at once, not when the new board's read lands.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        KanbanListCommand: () =>
            Promise.resolve({
                boards: [
                    { slug: "alpha", name: "Alpha" },
                    { slug: "beta", name: "Beta" },
                ],
            }),
        FactoryExportCommand: (_client: unknown, req: { board: string }) =>
            Promise.resolve({
                board: { id: "a", slug: req.board, name: "Alpha" },
                plan: { gates: [{ id: "draft-read", after: "progress", label: "Draft read" }] },
                rev: 1,
            }),
        // Alpha's ledger lands at once; Beta's never lands, so a switch can be watched mid-flight.
        FactoryLedgerCommand: (_client: unknown, req: { board: string }) =>
            req.board === "alpha"
                ? Promise.resolve({
                      board: { id: "a", slug: "alpha", name: "Alpha" },
                      factory: { template: "software", version: 1, rev: 1 },
                      changes: [{ id: "c1", actor: "builder", actor_kind: "agent", at: 1_700_000_000_000, kind: "create", summary: "Alpha made", undone: false, undoable: true }],
                  })
                : new Promise(() => undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";

import { create } from "./factory-instance";

afterEach(() => cleanup());

if (typeof globalThis.ResizeObserver === "undefined") {
    globalThis.ResizeObserver = class {
        observe(): void {}
        unobserve(): void {}
        disconnect(): void {}
    } as unknown as typeof ResizeObserver;
}

function mount(board: string): { view: ReturnType<typeof render>; setBoard: (board: string) => void; dispose: () => void } {
    let api!: { view: ReturnType<typeof render>; setBoard: (board: string) => void };
    const dispose = createRoot((dispose) => {
        const [meta, setMeta] = createSignal<Record<string, unknown>>({ view: "factory", "factory:board": board });
        const ctx = {
            blockId: "factory-1",
            meta,
            setMeta: async (patch: Record<string, unknown>) => {
                setMeta((current) => ({ ...current, ...patch }));
            },
            isFocused: () => true,
            visibility: () => "active" as const,
        } as PaneTabHostContext;
        const inst = create(ctx);
        const View = inst.component;
        const view = render(() => <View ctx={ctx} />);
        api = {
            view,
            setBoard: (next) => setMeta((current) => ({ ...current, "factory:board": next })),
        };
        return dispose;
    });
    return { ...api, dispose };
}

describe("an already-open Factory pane", () => {
    it("switches to the board a later open names, and clears the selection", async () => {
        const { view, setBoard, dispose } = mount("alpha");
        try {
            const select = () => view.container.querySelector("select");
            await vi.waitFor(() => expect(select()?.value).toBe("alpha"));
            const gate = view.container.querySelector("[data-factory-gate]");
            expect(gate).toBeTruthy();
            gate?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
            expect(view.container.querySelector(".factory-detail")).toBeTruthy();
            setBoard("beta");
            expect(select()?.value).toBe("beta");
            expect(view.container.querySelector(".factory-detail")).toBeNull();
        } finally {
            dispose();
        }
    });

    it("draws the checkpoints of the factory shown, and the built-in ones for a board with none", async () => {
        const { view, setBoard, dispose } = mount("alpha");
        try {
            await vi.waitFor(() => expect(view.container.querySelector("[data-factory-gate='draft-read']")).toBeTruthy());
            expect(view.container.querySelector("[data-factory-gate='spec-approval']")).toBeNull();
            setBoard("beta");
            expect(view.container.querySelector("[data-factory-gate='draft-read']")).toBeNull();
            expect(view.container.querySelector("[data-factory-gate='spec-approval']")).toBeTruthy();
        } finally {
            dispose();
        }
    });

    it("drops the previous board's ledger (and its Undo) the moment the board switches", async () => {
        const { view, setBoard, dispose } = mount("alpha");
        try {
            await vi.waitFor(() => expect(view.container.querySelector(".factory-ledger")?.textContent).toContain("Alpha made"));
            expect(view.container.querySelector(".factory-ledger button")).toBeTruthy();
            setBoard("beta");
            await vi.waitFor(() => expect(view.container.querySelector("select")?.value).toBe("beta"));
            expect(view.container.querySelector(".factory-ledger")).toBeNull();
        } finally {
            dispose();
        }
    });
});
