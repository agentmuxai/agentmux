// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An already-open Factory pane follows `factory:board`: a later open that names another board
 * switches the pane to it and clears the stage or gate that was selected.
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
        KanbanStageCountsCommand: (_client: unknown, req: { board: string }) =>
            Promise.resolve({ board: req.board, stages: [], now: 0 }),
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
            const node = view.container.querySelector("[data-factory-node]");
            expect(node).toBeTruthy();
            node?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
            expect(view.container.querySelector(".factory-detail")).toBeTruthy();
            setBoard("beta");
            expect(select()?.value).toBe("beta");
            expect(view.container.querySelector(".factory-detail")).toBeNull();
        } finally {
            dispose();
        }
    });
});
