// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = { pinned: false };

import type { LayoutModel } from "../lib/layoutModel";
import { magnifyNodeToggle } from "../lib/layoutMagnify";

function fakeModel(magnifiedNodeId: string) {
    const treeReducer = vi.fn();
    const atom = <T,>(value: T) => Object.assign(() => value, { _set: vi.fn() });
    const model = {
        magnifiedNodeId,
        treeReducer,
        lastEphemeralNodeId: "x",
        pinnedNodeId: h.pinned ? "n1" : null,
        leafs: atom([]),
        ephemeralNode: atom(undefined),
        getter: (a: () => unknown) => a(),
    } as unknown as LayoutModel;
    return { model, treeReducer };
}

beforeEach(() => {
    h.pinned = false;
});

describe("magnifyNodeToggle and the pinned pane", () => {
    it("maximizes an ordinary pane", () => {
        const { model, treeReducer } = fakeModel("");
        magnifyNodeToggle(model, "n1");
        expect(treeReducer).toHaveBeenCalledTimes(1);
    });

    it("does not maximize the pinned pane, from any control", () => {
        h.pinned = true;
        const { model, treeReducer } = fakeModel("");
        magnifyNodeToggle(model, "n1");
        expect(treeReducer).not.toHaveBeenCalled();
    });

    it("still restores a pinned pane that is already maximized", () => {
        h.pinned = true;
        const { model, treeReducer } = fakeModel("n1");
        magnifyNodeToggle(model, "n1");
        expect(treeReducer).toHaveBeenCalledTimes(1);
    });
});
