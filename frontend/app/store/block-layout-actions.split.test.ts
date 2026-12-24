// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const treeReducer = vi.fn();
const createBlockService = vi.fn((..._args: unknown[]) => Promise.resolve("new-1"));
const nodes: Record<string, { id: string }> = { "in-tab": { id: "node-1" } };
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({ treeReducer, getNodeByBlockId: (b: string) => nodes[b] }),
    LayoutTreeActionType: { InsertNode: "insert", SplitHorizontal: "sh", SplitVertical: "sv", ReplaceNode: "rn" },
    newLayoutNode: () => ({}),
}));
vi.mock("@/layout/lib/types", () => ({}));
vi.mock("@/layout/lib/layoutModelHooks", () => ({ peekLayoutModelForTab: () => undefined }));
vi.mock("./pin-actions", () => ({ pinPane: vi.fn(), unpinPane: vi.fn() }));
vi.mock("./pin-state", () => ({ pinnedPane: () => null }));
vi.mock("./services", () => ({ ObjectService: { CreateBlock: (...a: unknown[]) => createBlockService(...a) } }));
vi.mock("./shortcuts-recent", () => ({ recordBlockOpened: vi.fn() }));
vi.mock("./open-floating", () => ({ openBlockFloating: vi.fn() }));
vi.mock("@/util/platformutil", () => ({ isModKey: () => false }));
vi.mock("@/util/host-caps", () => ({ hostHas: () => true }));

import { createBlockSplitHorizontally, createBlockSplitVertically } from "./block-layout-actions";

const def = { meta: { view: "term" } } as BlockDef;

beforeEach(() => vi.clearAllMocks());

describe("a split of a pane that is not in the showing tab", () => {
    it.each([
        ["right", createBlockSplitHorizontally],
        ["down", createBlockSplitVertically],
    ])("%s: creates no block (a pinned pane drawn over this tab is a pane of another tab)", async (_name, split) => {
        await expect(split(def, "pinned", "after")).rejects.toThrow(/targetNodeId not found/);
        expect(createBlockService).not.toHaveBeenCalled();
        expect(treeReducer).not.toHaveBeenCalled();
    });

    it("still splits a pane of the showing tab", async () => {
        expect(await createBlockSplitHorizontally(def, "in-tab", "after")).toBe("new-1");
        expect(treeReducer).toHaveBeenCalledTimes(1);
    });
});
