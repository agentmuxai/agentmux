// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    workspace: { oid: "w1" } as { oid: string } | null,
    tab: "t2",
    pinned: [] as string[],
    pin: vi.fn(() => Promise.resolve()),
    unpin: vi.fn(() => Promise.resolve()),
    notify: vi.fn(),
}));
vi.mock("./global", () => ({
    atoms: { workspace: () => h.workspace, activeTabId: () => h.tab },
    pushNotification: h.notify,
}));
vi.mock("./pin-state", () => ({ paneIsPinned: (blockId: string) => h.pinned.includes(blockId) }));
vi.mock("./services", () => ({
    WorkspaceService: { PinBlockToWindow: h.pin, UnpinBlockFromWindow: h.unpin },
}));

import { pinPane, togglePin, unpinPane } from "./pin-actions";

beforeEach(() => {
    vi.clearAllMocks();
    h.workspace = { oid: "w1" };
    h.pinned = [];
});

describe("pinning", () => {
    it("asks the server to pin the pane, and sends no place and no size", async () => {
        await pinPane("a");
        expect(h.pin).toHaveBeenCalledWith("w1", "a");
    });

    it("does nothing for a pane that is pinned already, or with no workspace", async () => {
        h.pinned = ["a"];
        await pinPane("a");
        h.workspace = null;
        await pinPane("b");
        expect(h.pin).not.toHaveBeenCalled();
    });

    it("says the server's own reason when it refuses", async () => {
        h.pin.mockRejectedValueOnce(new Error("One pane is pinned to a window at a time: unpin the pinned pane first."));
        await pinPane("a");
        expect(h.notify).toHaveBeenCalledWith(
            expect.objectContaining({ title: "Not pinned", message: "One pane is pinned to a window at a time: unpin the pinned pane first." })
        );
    });
});

describe("unpinning", () => {
    it("names the tab that is showing, which takes the pane when it is not the pane's own", async () => {
        h.pinned = ["a"];
        await unpinPane("a");
        expect(h.unpin).toHaveBeenCalledWith("w1", "a", "t2");
    });

    it("does nothing for a pane that is not pinned", async () => {
        await unpinPane("a");
        expect(h.unpin).not.toHaveBeenCalled();
    });

    it("says why when the server refuses", async () => {
        h.pinned = ["a"];
        h.unpin.mockRejectedValueOnce(new Error("unpin failed: the tab is gone"));
        await unpinPane("a");
        expect(h.notify).toHaveBeenCalledWith(expect.objectContaining({ title: "Not unpinned", message: "unpin failed: the tab is gone" }));
    });

    it("toggles by whether the pane is pinned", async () => {
        await togglePin("a");
        expect(h.pin).toHaveBeenCalledTimes(1);
        h.pinned = ["a"];
        await togglePin("a");
        expect(h.unpin).toHaveBeenCalledTimes(1);
    });
});
