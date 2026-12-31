// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Replacing a pane's content finds the layout that holds the pane before it creates or deletes anything: the pinned pane
 * of another tab is drawn over the showing one, so the showing tab's layout does not hold it.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    log: [] as string[],
    pinned: null as null | { blockId: string; tabId: string; members: string[] },
    stack: undefined as string[] | undefined,
}));

const model = (name: string, blocks: string[]) => ({
    getNodeByBlockId: (id: string) =>
        blocks.includes(id) ? { id: `node-${id}`, data: { blockId: id, blockStack: h.stack } } : undefined,
    treeReducer: (a: { targetNodeId: string }) => h.log.push(`replace ${name} ${a.targetNodeId}`),
});
const showing = model("showing", ["in-tab"]);
const home = model("home", ["pinned"]);

vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => showing,
    LayoutTreeActionType: { ReplaceNode: "replace" },
    newLayoutNode: () => ({}),
    openBlockInStack: async (_model: unknown, target: { blockId: string }, view: string) => {
        h.log.push(`add tab ${view} beside ${target.blockId}`);
        return "new";
    },
    moveBlockInStack: (_model: unknown, blockId: string, target: string, position: string) =>
        void h.log.push(`move tab ${blockId} ${position} ${target}`),
    closeBlockInStack: async (_model: unknown, nodeId: string, blockId: string, opts: { confirmed?: boolean }) =>
        void h.log.push(`close tab ${blockId} of ${nodeId} confirmed=${opts.confirmed}`),
}));
vi.mock("@/layout/lib/layoutModelHooks", () => ({ peekLayoutModelForTab: (id: string) => (id === "t1" ? home : undefined) }));
vi.mock("./pin-state", () => ({ pinnedPane: () => h.pinned }));
vi.mock("./pin-actions", () => ({
    pinPane: async (id: string) => void h.log.push(`pin ${id}`),
    unpinPane: async (id: string) => void h.log.push(`unpin ${id}`),
}));
vi.mock("./float-modifier", () => ({ takeFloatRequest: () => false }));
vi.mock("./pane-open-marks", () => ({ notePaneOpen: vi.fn() }));
vi.mock("./shortcuts-recent", () => ({ recordBlockOpened: vi.fn() }));
vi.mock("./services", () => ({
    ObjectService: {
        CreateBlock: async (...args: unknown[]) => {
            h.log.push(`create tab=${String(args[2] ?? "active")}`);
            return "new";
        },
        DeleteBlock: async (id: string) => void h.log.push(`delete ${id}`),
    },
}));

import { replaceBlock, tabsOfPane } from "./block-layout-actions";

beforeEach(() => {
    vi.useFakeTimers();
    h.log.length = 0;
    h.stack = undefined;
    h.pinned = { blockId: "pinned", tabId: "t1", members: ["pinned"] };
});
afterEach(() => vi.useRealTimers());

const run = async (id: string) => {
    await replaceBlock(id, { meta: { view: "term" } }, true);
    await vi.advanceTimersByTimeAsync(400);
};

describe("replaceBlock", () => {
    it("creates nothing and deletes nothing for a block no layout holds", async () => {
        await expect(run("gone")).rejects.toThrow("gone");
        await vi.advanceTimersByTimeAsync(400);
        expect(h.log).toEqual([]);
    });

    it("says which tabs a replaced pane takes with it, in the showing tab or the pinned one", () => {
        expect(tabsOfPane("in-tab")).toEqual(["in-tab"]);
        h.stack = ["pinned", "editor"];
        expect(tabsOfPane("pinned")).toEqual(["pinned", "editor"]);
        expect(tabsOfPane("gone")).toEqual(["gone"]);
    });

    it("swaps only the shown tab of a pane with several, so the others stay", async () => {
        h.stack = ["in-tab", "agent"];
        await run("in-tab");
        expect(h.log).toEqual([
            "add tab term beside in-tab",
            "move tab new before in-tab",
            "close tab in-tab of node-in-tab confirmed=true",
        ]);
    });

    it("moves the pin to the new tab before the pinned one closes", async () => {
        h.stack = ["pinned", "agent"];
        await run("pinned");
        expect(h.log).toEqual([
            "add tab term beside pinned",
            "move tab new before pinned",
            "unpin pinned",
            "pin new",
            "close tab pinned of node-pinned confirmed=true",
        ]);
    });

    it("replaces a pane of the showing tab", async () => {
        await run("in-tab");
        expect(h.log).toEqual(["create tab=active", "replace showing node-in-tab", "delete in-tab"]);
    });

    it("replaces the pinned pane of another tab in its own tab, and keeps it pinned", async () => {
        await run("pinned");
        expect(h.log).toEqual(["create tab=t1", "replace home node-pinned", "unpin pinned", "pin new", "delete pinned"]);
    });

    it("keeps a pane pinned when the tab replaced is not the one the pin is on", async () => {
        h.pinned = { blockId: "pinned", tabId: "t1", members: ["pinned", "in-tab"] };
        await run("in-tab");
        expect(h.log).toEqual(["create tab=active", "replace showing node-in-tab", "unpin pinned", "pin new", "delete in-tab"]);
    });
});
