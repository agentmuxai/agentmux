// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({ TmuxWindowCommand: vi.fn() }));

vi.mock("./tmux-close-panel", () => ({
    tmuxWindowOf: () => ({ connection: "local", session: "demo", window: "@2", name: "zsh" }),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("../view/term/term-cell-size", () => ({ cellSizeOf: () => ({ width: 8, height: 16 }) }));

import { terminalArea, useTmuxWindowSize, windowCells } from "./tmux-window-size";

const CELL = { width: 8, height: 16 };

describe("the size of a mirrored window", () => {
    it("counts whole cells in the area", () => {
        expect(windowCells({ width: 805, height: 487 }, CELL)).toEqual({ cols: 100, rows: 30 });
    });

    it("is nothing without an area or a cell, or when not one cell fits", () => {
        expect(windowCells({ width: 0, height: 400 }, CELL)).toBeNull();
        expect(windowCells({ width: 800, height: 400 }, { width: 0, height: 16 })).toBeNull();
        expect(windowCells({ width: 7, height: 400 }, CELL)).toBeNull();
    });

    it("keeps to the most tmux takes", () => {
        expect(windowCells({ width: 80000, height: 80000 }, CELL)).toEqual({ cols: 1000, rows: 1000 });
    });

    it("has no area when the tab holds no terminal", () => {
        expect(terminalArea(document.createElement("div"))).toBeNull();
    });
});

describe("keeping the window the size of the tab", () => {
    let root: HTMLElement;
    beforeEach(() => {
        vi.useFakeTimers();
        vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
        rpc.TmuxWindowCommand.mockReset();
        root = document.createElement("div");
        const term = document.createElement("div");
        term.className = "term-connectelem";
        term.getBoundingClientRect = () => ({ left: 0, top: 0, right: 800, bottom: 480, width: 800, height: 480 }) as DOMRect;
        Object.defineProperty(term, "clientWidth", { value: 800 });
        root.appendChild(term);
    });
    afterEach(() => {
        vi.useRealTimers();
        vi.unstubAllGlobals();
    });

    const sizes = () => rpc.TmuxWindowCommand.mock.calls.map(([, req]) => `${req.cols}x${req.rows}`);

    it("sends the size once, and again after the link to tmux came back", async () => {
        rpc.TmuxWindowCommand.mockResolvedValue({ sent: true });
        const [link, setLink] = createSignal<unknown>("up");
        const dispose = createRoot((d) => {
            useTmuxWindowSize(() => "t1", () => root, () => ["b1"], link);
            return d;
        });
        await vi.advanceTimersByTimeAsync(200);
        expect(sizes()).toEqual(["100x30"]);
        await vi.advanceTimersByTimeAsync(1000);
        expect(sizes()).toEqual(["100x30"]);
        setLink("down");
        setLink("up");
        await vi.advanceTimersByTimeAsync(200);
        expect(sizes()).toEqual(["100x30", "100x30"]);
        dispose();
    });

    it("asks again while no mirror holds the window, instead of counting the size as taken", async () => {
        rpc.TmuxWindowCommand.mockResolvedValueOnce({ sent: false }).mockResolvedValue({ sent: true });
        const dispose = createRoot((d) => {
            useTmuxWindowSize(() => "t1", () => root, () => ["b1"], () => "down");
            return d;
        });
        await vi.advanceTimersByTimeAsync(200);
        expect(sizes()).toEqual(["100x30"]);
        await vi.advanceTimersByTimeAsync(400);
        expect(sizes()).toEqual(["100x30", "100x30"]);
        await vi.advanceTimersByTimeAsync(2000);
        expect(sizes()).toEqual(["100x30", "100x30"]);
        dispose();
    });
});
