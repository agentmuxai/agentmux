// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

vi.mock("./tmux-close-panel", () => ({ tmuxWindowOf: () => null }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { terminalArea, windowCells } from "./tmux-window-size";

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
