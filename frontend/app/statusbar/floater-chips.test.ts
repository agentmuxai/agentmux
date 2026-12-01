// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A floating pane in the status bar shows the pane type of the tab it has SELECTED, read from the shared objects.

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/pane-tab-registry", () => {
    const icons: Record<string, string> = { term: "terminal", browser: "globe", agent: "sparkles" };
    const labels: Record<string, string> = { term: "Terminal", browser: "Browser", agent: "Agent" };
    return {
        paneTabIconFor: (view?: string) => icons[view ?? ""] ?? "square",
        paneTabLabelFor: (view?: string) => labels[view ?? ""] ?? "Pane",
        getPaneTab: () => undefined,
    };
});

import { floaterChip, floaterName, readFloater, selectedBlockId, tabCountBadge, tabTitle, type ReadObject } from "./floater-chips";

const leaf = (blockId: string, blockStack?: string[]) => ({ id: `n-${blockId}`, data: { blockId, blockStack, activeBlockId: blockId } });

/** Objects by reference, as a window would hold them. */
function store(objs: Record<string, unknown>): ReadObject {
    return ((oref: string) => objs[oref]) as ReadObject;
}

/** A floater window `w1` whose tab holds `blocks` (view by block id) in one pane whose visible tab is `visible`. */
function floater(blocks: Record<string, Record<string, unknown>>, visible: string) {
    const ids = Object.keys(blocks);
    const objs: Record<string, unknown> = {
        "window:w1": { workspaceid: "ws1" },
        "workspace:ws1": { name: "Tools", activetabid: "t1" },
        "tab:t1": { blockids: ids, layoutstate: "l1" },
        "layout:l1": { rootnode: leaf(visible, ids) },
    };
    for (const id of ids) objs[`block:${id}`] = { meta: blocks[id] };
    return store(objs);
}

const entry = { label: "floating-1", windowId: "w1" };
const plain = () => undefined;

describe("selectedBlockId", () => {
    it("is the visible tab of the first pane, not the first tab", () => {
        expect(selectedBlockId(leaf("b", ["a", "b"]), ["a", "b"])).toBe("b");
    });
    it("is the first tab when the layout is not known yet or names a block the floater does not hold", () => {
        expect(selectedBlockId(undefined, ["a", "b"])).toBe("a");
        expect(selectedBlockId(leaf("z", ["a", "z"]), ["a", "b"])).toBe("a");
    });
    it("is nothing for a floater with no tab", () => {
        expect(selectedBlockId(undefined, [])).toBeUndefined();
    });
});

describe("floaterChip", () => {
    it("takes the icon and colour of the selected tab, and follows a change of selection", () => {
        const blocks = { a: { view: "term" }, b: { view: "browser", "pane:color": "#c0392b" } };
        const colorOf = (meta: { view?: string } | undefined) => (meta?.view === "browser" ? "red" : "grey");
        const onA = floaterChip(floater(blocks, "a"), entry, 0, colorOf as never);
        expect([onA.icon, onA.color, onA.name]).toEqual(["terminal", "grey", "Terminal"]);
        const onB = floaterChip(floater(blocks, "b"), entry, 0, colorOf as never);
        expect([onB.icon, onB.color, onB.name]).toEqual(["globe", "red", "Browser"]);
    });

    it("counts every tab of the floater", () => {
        const one = floaterChip(floater({ a: { view: "term" } }, "a"), entry, 0, plain);
        const three = floaterChip(floater({ a: { view: "term" }, b: { view: "term" }, c: { view: "agent" } }, "c"), entry, 0, plain);
        expect([one.tabCount, three.tabCount]).toEqual([1, 3]);
    });

    it("has no colour of its own for a floater that has not loaded, and a plain icon", () => {
        const chip = floaterChip(store({}), entry, 1, plain);
        expect([chip.icon, chip.color, chip.tabCount, chip.name]).toEqual(["square", undefined, 0, "Pane 2"]);
    });
});

describe("floaterName", () => {
    it("names the floater after its selected tab, not its first", () => {
        const read = floater({ a: { view: "term" }, b: { view: "agent" } }, "b");
        expect(floaterName(readFloater(read, "w1"), 0)).toBe("Agent");
    });
    it("falls back to the workspace name, then the place in the list", () => {
        const read = floater({ a: {} }, "a");
        expect(floaterName(readFloater(read, "w1"), 0)).toBe("Tools");
        expect(floaterName({ blockIds: [] }, 2)).toBe("Pane 3");
    });
});

describe("tabTitle", () => {
    it("is what the pane set, else its type's label", () => {
        expect(tabTitle({ meta: { view: "term", "pane:label": "build" } } as never)).toBe("build");
        expect(tabTitle({ meta: { view: "term" } } as never)).toBe("Terminal");
    });
});

describe("tabCountBadge", () => {
    it("shows nothing for one tab, the count up to 9, then 9+", () => {
        expect([0, 1, 2, 9, 10].map(tabCountBadge)).toEqual([undefined, undefined, "2", "9", "9+"]);
    });
});
