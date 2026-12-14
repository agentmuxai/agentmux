// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ activeTab: "t1", pane: { blockId: "a", tabId: "t1", nodeId: "n", members: ["a", "a2"] } }));
vi.mock("@/app/store/global", () => ({ atoms: { activeTabId: () => h.activeTab } }));
vi.mock("@/app/store/pin-state", () => ({ pinnedPane: () => h.pane }));
vi.mock("@/app/store/pin-actions", () => ({
    togglePin: vi.fn(),
    paneIsPinned: (blockId: string) => h.pane.members.includes(blockId),
}));
vi.mock("@/app/keybindings", () => ({ shortcutFor: () => "" }));

import { pinMenuItems, pinnedMenuOmit } from "./pin-menu";

beforeEach(() => {
    h.activeTab = "t1";
});

describe("pinnedMenuOmit", () => {
    it("drops Magnify for a pinned pane, by any of its tabs, and nothing for another pane", () => {
        expect(pinnedMenuOmit("a")).toEqual(["magnify"]);
        expect(pinnedMenuOmit("a2")).toEqual(["magnify"]);
        expect(pinnedMenuOmit("b")).toEqual([]);
    });

    it("drops the split too while a tab that is not the pane's own shows: the new pane would open off screen", () => {
        h.activeTab = "t2";
        expect(pinnedMenuOmit("a")).toEqual(["magnify", "split"]);
        expect(pinnedMenuOmit("b")).toEqual([]);
    });
});

describe("pinMenuItems", () => {
    it("offers Unpin for a pinned pane and Pin for any other", () => {
        expect(pinMenuItems("a")[0].label).toBe("Unpin from window tab");
        expect(pinMenuItems("b")[0].label).toBe("Pin to window tab");
    });
});
