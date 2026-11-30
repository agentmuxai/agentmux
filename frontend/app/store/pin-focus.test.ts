// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    workspace: { pinshelftabid: "shelf" } as { pinshelftabid: string } | null,
    tabModel: { focusedNode: () => ({ data: { blockId: "in-tab" } }) },
    shelfModel: { focusedNode: () => ({ data: { blockId: "in-band" } }) } as { focusedNode: () => unknown } | undefined,
}));
vi.mock("@/app/store/global", () => ({ atoms: { workspace: () => h.workspace } }));
vi.mock("@/layout/lib/layoutModelHooks", () => ({
    getLayoutModelForStaticTab: () => h.tabModel,
    peekLayoutModelForTab: (id: string) => (id === "shelf" ? h.shelfModel : undefined),
}));

import { bandLayoutModelInFocus, focusedLayoutModel, focusedPaneBlockId } from "./pin-focus";

/** A page with a pin band and a tab area, each holding a focusable element; focus goes to `which`. */
function focusIn(which: "band" | "tab"): void {
    document.body.innerHTML = `<div data-pin-band><input id="band" /></div><div data-pin-area><input id="tab" /></div>`;
    (document.getElementById(which) as HTMLInputElement).focus();
}

beforeEach(() => {
    h.workspace = { pinshelftabid: "shelf" };
    h.shelfModel = { focusedNode: () => ({ data: { blockId: "in-band" } }) };
});

describe("focusedPaneBlockId", () => {
    it("is the band's focused pane when focus is in the band", () => {
        focusIn("band");
        expect(focusedPaneBlockId()).toBe("in-band");
    });

    it("is the showing tab's focused pane when focus is in the tab", () => {
        focusIn("tab");
        expect(focusedPaneBlockId()).toBe("in-tab");
    });

    it("falls back to the tab when the shelf has no layout model or the window has no shelf", () => {
        focusIn("band");
        h.shelfModel = undefined;
        expect(focusedPaneBlockId()).toBe("in-tab");
        h.shelfModel = { focusedNode: () => ({ data: { blockId: "in-band" } }) };
        h.workspace = null;
        expect(focusedPaneBlockId()).toBe("in-tab");
    });
});

describe("the layout a pane command acts on", () => {
    it("is the shelf's when focus is in the band, so close and magnify reach the pinned pane", () => {
        focusIn("band");
        expect(bandLayoutModelInFocus()).toBe(h.shelfModel);
        expect(focusedLayoutModel()).toBe(h.shelfModel);
    });

    it("is the showing tab's when focus is in the tab", () => {
        focusIn("tab");
        expect(bandLayoutModelInFocus()).toBeUndefined();
        expect(focusedLayoutModel()).toBe(h.tabModel);
    });
});
