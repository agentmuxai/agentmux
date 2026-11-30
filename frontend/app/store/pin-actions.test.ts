// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    workspace: { oid: "w1", pins: [] as { blockid: string; edge: string; size: number; order: number }[], pinshelftabid: "" },
    tab: "t1",
    pin: vi.fn(() => Promise.resolve()),
    unpin: vi.fn(() => Promise.resolve()),
    setPin: vi.fn(() => Promise.resolve()),
    notify: vi.fn(),
}));
vi.mock("./global", () => ({
    atoms: { workspace: () => h.workspace, activeTabId: () => h.tab },
    pushNotification: h.notify,
}));
vi.mock("./services", () => ({
    WorkspaceService: { PinBlockToWindow: h.pin, UnpinBlockFromWindow: h.unpin, SetPin: h.setPin },
}));

import { pinPane, pinPlacementFor, setPinBand, togglePin, unpinPane } from "./pin-actions";

const rect = (left: number, top: number, width: number, height: number) =>
    ({ left, top, width, height, right: left + width, bottom: top + height, x: left, y: top, toJSON: () => ({}) }) as DOMRect;

/** A tab area of 1000 x 600 holding a pane `blockId` at `pane`. */
function screen(blockId: string, pane: DOMRect): void {
    document.body.innerHTML = `<div data-pin-area><div data-blockid="${blockId}"></div></div>`;
    document.querySelector("[data-pin-area]")!.getBoundingClientRect = () => rect(0, 0, 1000, 600);
    document.querySelector(`[data-blockid="${blockId}"]`)!.getBoundingClientRect = () => pane;
}

beforeEach(() => {
    vi.clearAllMocks();
    h.workspace.pins = [];
    document.body.innerHTML = "";
});

describe("pinPlacementFor", () => {
    it("is the edge the pane is nearest to, at the pane's own thickness", () => {
        screen("a", rect(600, 0, 300, 600));
        expect(pinPlacementFor("a")).toEqual({ edge: "right", size: 0.3 });
    });

    it("falls back to the left at the default thickness when the pane is not on screen", () => {
        document.body.innerHTML = "";
        expect(pinPlacementFor("gone")).toEqual({ edge: "left", size: 0.3 });
    });
});

describe("pinning", () => {
    it("asks the server to pin the pane of the tab that is showing", async () => {
        screen("a", rect(0, 0, 250, 600));
        await pinPane("a");
        expect(h.pin).toHaveBeenCalledWith("w1", "a", "t1", "left", 0.25);
    });

    it("does nothing for a pane that is pinned already", async () => {
        h.workspace.pins = [{ blockid: "a", edge: "left", size: 0.3, order: 0 }];
        await pinPane("a");
        expect(h.pin).not.toHaveBeenCalled();
    });

    it("says why when the server refuses", async () => {
        h.pin.mockRejectedValueOnce(new Error("No room to pin here: unpin another pane first."));
        await pinPane("a");
        expect(h.notify).toHaveBeenCalledWith(expect.objectContaining({ title: "Not pinned", message: "No room to pin here: unpin another pane first." }));
    });
});

describe("unpinning", () => {
    it("puts the pane into the tab that is showing", async () => {
        h.workspace.pins = [{ blockid: "a", edge: "left", size: 0.3, order: 0 }];
        await unpinPane("a");
        expect(h.unpin).toHaveBeenCalledWith("w1", "a", "t1");
    });

    it("does nothing for a pane that is not pinned", async () => {
        await unpinPane("a");
        expect(h.unpin).not.toHaveBeenCalled();
    });

    it("toggles by whether the pane is pinned", async () => {
        screen("a", rect(0, 0, 300, 600));
        await togglePin("a");
        expect(h.pin).toHaveBeenCalledTimes(1);
        h.workspace.pins = [{ blockid: "a", edge: "left", size: 0.3, order: 0 }];
        await togglePin("a");
        expect(h.unpin).toHaveBeenCalledTimes(1);
    });
});

describe("the band", () => {
    it("is changed through its first pane", async () => {
        h.workspace.pinshelftabid = "shelf";
        h.workspace.pins = [
            { blockid: "b", edge: "left", size: 0.3, order: 1 },
            { blockid: "a", edge: "left", size: 0.3, order: 0 },
        ];
        await setPinBand("top", 0.2);
        expect(h.setPin).toHaveBeenCalledWith("w1", "a", "top", 0.2);
    });
});
