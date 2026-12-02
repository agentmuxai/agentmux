// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createSignal } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

type Leaf = { id: string; data: { blockId: string; blockStack?: string[]; activeBlockId?: string } };

const [workspace, setWorkspace] = createSignal<{ tabids: string[]; pinnedtabids?: string[]; pins?: { blockid: string; order: number }[] } | null>(null);
const [tabBlocks, setTabBlocks] = createSignal<Record<string, string[]>>({});
const [leafs, setLeafs] = createSignal<Record<string, Leaf[]>>({});

const models: Record<string, { leafs: () => Leaf[] }> = {};
vi.mock("@/app/store/global", () => ({
    atoms: { workspace: () => workspace() },
    MOS: {
        makeORef: (otype: string, oid: string) => `${otype}:${oid}`,
        getMuxObjectAtom: (oref: string) => () => {
            const blockids = tabBlocks()[oref.slice("tab:".length)];
            return blockids ? { blockids } : undefined;
        },
    },
}));
vi.mock("@/layout/lib/layoutModelHooks", () => ({
    getLayoutModelForTabById: (tabId: string) => (models[tabId] ??= { leafs: () => leafs()[tabId] ?? [] }),
}));
vi.mock("@/layout/lib/layoutStack", () => ({
    effectiveStack: (data: Leaf["data"]) => data.blockStack ?? [data.blockId],
}));

import { paneIsPinned, pinnedPane, tabHolding } from "./pin-state";

beforeEach(() => {
    setWorkspace({ tabids: ["t1", "t2"], pins: [{ blockid: "a", order: 0 }] });
    setTabBlocks({ t1: ["a", "b"], t2: ["c"] });
    setLeafs({ t1: [{ id: "n-a", data: { blockId: "a" } }, { id: "n-b", data: { blockId: "b" } }], t2: [{ id: "n-c", data: { blockId: "c" } }] });
});

describe("tabHolding", () => {
    it("is the tab whose block list holds the block, or none", () => {
        const blocks: Record<string, string[]> = { t1: ["a"], t2: ["b"] };
        expect(tabHolding(["t1", "t2"], "b", (id) => blocks[id])).toBe("t2");
        expect(tabHolding(["t1", "t2"], "gone", (id) => blocks[id])).toBeNull();
        expect(tabHolding(["t9"], "a", (id) => blocks[id])).toBeNull();
    });
});

describe("pinnedPane", () => {
    it("is read from the pane's own tab: its tab, its node and its tabs", () => {
        expect(pinnedPane()).toEqual({ blockId: "a", tabId: "t1", nodeId: "n-a", members: ["a"], shownBlockId: "a" });
        expect(paneIsPinned("a")).toBe(true);
        expect(paneIsPinned("b")).toBe(false);
    });

    it("is none with no pin", () => {
        setWorkspace({ tabids: ["t1", "t2"] });
        expect(pinnedPane()).toBeNull();
        expect(paneIsPinned("a")).toBe(false);
    });

    it("covers every tab of a pane that has several: the pin is on one of them", () => {
        setLeafs({ t1: [{ id: "n-a", data: { blockId: "a2", blockStack: ["a2", "a"] } }] });
        expect(pinnedPane()).toEqual({ blockId: "a", tabId: "t1", nodeId: "n-a", members: ["a2", "a"], shownBlockId: "a" });
        expect(paneIsPinned("a2")).toBe(true);
    });

    it("follows the pane to the tab it moves to", () => {
        setTabBlocks({ t1: ["b"], t2: ["c", "a"] });
        setLeafs({ t1: [{ id: "n-b", data: { blockId: "b" } }], t2: [{ id: "n-c", data: { blockId: "c" } }, { id: "n-a2", data: { blockId: "a" } }] });
        expect(pinnedPane()).toEqual({ blockId: "a", tabId: "t2", nodeId: "n-a2", members: ["a"], shownBlockId: "a" });
    });

    it("has no node while its tab's layout does not hold it yet, and is none while no tab lists its block", () => {
        setLeafs({ t1: [] });
        expect(pinnedPane()).toEqual({ blockId: "a", tabId: "t1", nodeId: null, members: ["a"], shownBlockId: "a" });
        setTabBlocks({ t1: ["b"], t2: ["c"] });
        expect(pinnedPane()).toBeNull();
    });
});

describe("the tab of the pane that shows", () => {
    it("is the pane's active tab, which a browser clip must follow, and falls back to the pinned block", () => {
        setLeafs({ t1: [{ id: "n-a", data: { blockId: "a2", blockStack: ["a2", "a"], activeBlockId: "a2" } }] });
        expect(pinnedPane()?.shownBlockId).toBe("a2");
        setLeafs({ t1: [{ id: "n-a", data: { blockId: "a2", blockStack: ["a2", "a"], activeBlockId: "gone" } }] });
        expect(pinnedPane()?.shownBlockId).toBe("a");
    });
});
