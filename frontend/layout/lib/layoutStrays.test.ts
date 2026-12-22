// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const blocks: Record<string, { meta: Record<string, unknown>; parentoref?: string }> = {};
vi.mock("@/app/store/global", () => ({
    MOS: { makeORef: (_t: string, id: string) => id, getObjectValue: (id: string) => blocks[id] },
}));
vi.mock("./layoutIntents", () => ({ isLayoutQuiet: () => true }));
vi.mock("./layoutNode", () => ({ newLayoutNode: (_a: unknown, _b: unknown, _c: unknown, data: { blockId: string }) => ({ id: `node-${data.blockId}`, data }) }));

import { healStrayPanes, strayAgentPanes } from "./layoutStrays";

const agent = (extra: Record<string, unknown> = {}, parentoref = "tab:t1") => ({ meta: { view: "agent", ...extra }, parentoref });

/** A layout with a tree whose panes are `placed`; `treeReducer` records what it is asked to insert. */
function model(placed: string[], hasTree = true) {
    const inserted: string[] = [];
    return {
        inserted,
        treeState: hasTree ? { rootNode: { id: "root" } } : {},
        getNodeByBlockId: (b: string) => (placed.includes(b) ? { id: `node-${b}` } : null),
        treeReducer: (a: { node: { data: { blockId: string } } }) => {
            inserted.push(a.node.data.blockId);
            placed.push(a.node.data.blockId);
        },
    } as any;
}

beforeEach(() => {
    for (const k of Object.keys(blocks)) delete blocks[k];
});

describe("strayAgentPanes", () => {
    const has = (placed: string[]) => (b: string) => placed.includes(b);

    it("names the agent panes the tab lists with no node, and only those", () => {
        const candidates = [
            { blockId: "placed", ...agent() },
            { blockId: "lost", ...agent() },
            { blockId: "term", meta: { view: "term" }, parentOref: "tab:t1" },
            { blockId: "parked", ...agent({ "agent:parked": true }) },
            { blockId: "reader", ...agent({ "agent:historyTabFor": "agent-9" }) },
            { blockId: "sub", ...agent({}, "block:parent") },
        ].map((c: any) => ({ blockId: c.blockId, meta: c.meta, parentOref: c.parentoref ?? c.parentOref }));
        expect(strayAgentPanes("t1", candidates, has(["placed"]))).toEqual(["lost"]);
    });
});

describe("healStrayPanes", () => {
    it("gives each stray a node, once, and leaves placed panes alone", () => {
        blocks.a = agent();
        blocks.b = agent();
        blocks.c = agent();
        const m = model(["a"]);
        const tab = { oid: "t1", blockids: ["a", "b", "c"] } as Tab;
        expect(healStrayPanes(m, tab)).toEqual(["b", "c"]);
        expect(m.inserted).toEqual(["b", "c"]);
        expect(healStrayPanes(m, tab)).toEqual([]);
    });

    it("waits for a layout that has no tree yet, and for a block that is not loaded", () => {
        blocks.a = agent();
        expect(healStrayPanes(model([], false), { oid: "t1", blockids: ["a"] } as Tab)).toEqual([]);
        const m = model([]);
        expect(healStrayPanes(m, { oid: "t1", blockids: ["not-loaded"] } as Tab)).toEqual([]);
        expect(m.inserted).toEqual([]);
    });

    it("does not give a parked agent a pane: opening it attaches one", () => {
        blocks.a = agent({ "agent:parked": true });
        const m = model([]);
        expect(healStrayPanes(m, { oid: "t1", blockids: ["a"] } as Tab)).toEqual([]);
    });
});
