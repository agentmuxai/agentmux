// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";

type Pane = { blockId: string; tabId: string; nodeId: string | null; members: string[] };

const h = vi.hoisted(() => ({
    pane: null as Pane | null,
    activeTab: "t2",
    showingModel: { focusedNode: () => ({ data: { blockId: "in-tab" } }) },
    homeModel: { focusedNode: () => ({ data: { blockId: "pinned" } }) } as { focusedNode: () => unknown } | undefined,
}));
vi.mock("@/app/store/global", () => ({ atoms: { activeTabId: () => h.activeTab } }));
vi.mock("@/app/store/pin-state", () => ({ pinnedPane: () => h.pane }));
vi.mock("@/layout/lib/layoutModelHooks", () => ({
    getLayoutModelForStaticTab: () => h.showingModel,
    peekLayoutModelForTab: (id: string) => (id === "t1" ? h.homeModel : undefined),
}));

import { focusedLayoutModel, focusedPaneBlockId, inPinnedPaneOverAnotherTab, pinnedLayoutModelInFocus } from "./pin-focus";
import { resetPinRegion } from "./pin-region";

/** The pinned pane (two tabs: `pinned` and `second`) and a pane of the showing tab; focus goes into `which`. */
function focusIn(which: "pinned" | "second" | "in-tab"): void {
    document.body.innerHTML = `
        <div data-blockid="pinned"><input id="pinned" /></div>
        <div data-blockid="second"><input id="second" /></div>
        <div data-blockid="in-tab"><input id="in-tab" /></div>`;
    (document.getElementById(which) as HTMLInputElement).focus();
}

beforeEach(() => {
    resetPinRegion();
    h.pane = { blockId: "pinned", tabId: "t1", nodeId: "n1", members: ["pinned", "second"] };
    h.activeTab = "t2";
    h.homeModel = { focusedNode: () => ({ data: { blockId: "pinned" } }) };
});

describe("the layout a pane command acts on", () => {
    it("is the pinned pane's own tab's while the person works in it, so close reaches the pinned pane", () => {
        focusIn("pinned");
        expect(pinnedLayoutModelInFocus()).toBe(h.homeModel);
        expect(focusedLayoutModel()).toBe(h.homeModel);
    });

    it("is found through any tab of the pinned pane", () => {
        focusIn("second");
        expect(pinnedLayoutModelInFocus()).toBe(h.homeModel);
    });

    it("is the showing tab's while the person works in one of its panes, or nothing is pinned", () => {
        focusIn("in-tab");
        expect(pinnedLayoutModelInFocus()).toBeUndefined();
        expect(focusedLayoutModel()).toBe(h.showingModel);
        focusIn("pinned");
        h.pane = null;
        expect(focusedLayoutModel()).toBe(h.showingModel);
    });

    it("falls back to the showing tab's while the pinned pane's tab has no layout yet", () => {
        focusIn("pinned");
        h.homeModel = undefined;
        expect(focusedLayoutModel()).toBe(h.showingModel);
    });
});

describe("focusedPaneBlockId", () => {
    it("is the pinned block while the person works in the pinned pane, whichever tab shows", () => {
        focusIn("second");
        expect(focusedPaneBlockId()).toBe("pinned");
    });

    it("is the showing tab's focused pane otherwise", () => {
        focusIn("in-tab");
        expect(focusedPaneBlockId()).toBe("in-tab");
    });
});

describe("inPinnedPaneOverAnotherTab", () => {
    it("is true only while the person works in the pinned pane and a tab that is not its own shows", () => {
        focusIn("pinned");
        expect(inPinnedPaneOverAnotherTab()).toBe(true);
        h.activeTab = "t1";
        expect(inPinnedPaneOverAnotherTab()).toBe(false);
        h.activeTab = "t2";
        focusIn("in-tab");
        expect(inPinnedPaneOverAnotherTab()).toBe(false);
    });
});
