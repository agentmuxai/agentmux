// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ pins: [{ blockid: "a", edge: "left", size: 0.3, order: 0 }] }));
vi.mock("@/app/store/global", () => ({ atoms: { workspace: () => ({ pins: h.pins }) } }));
vi.mock("@/app/store/pin-actions", () => ({
    togglePin: vi.fn(),
    paneIsPinned: (blockId: string) => h.pins.some((p) => p.blockid === blockId),
}));
vi.mock("@/app/keybindings", () => ({ shortcutFor: () => "" }));

import { pinMenuItems, pinnedMenuOmit } from "./pin-menu";

describe("pinnedMenuOmit", () => {
    it("drops the split section of a pinned pane, which is not in the showing tab's layout", () => {
        expect(pinnedMenuOmit("a")).toEqual(["split"]);
        expect(pinnedMenuOmit("b")).toEqual([]);
    });
});

describe("pinMenuItems", () => {
    it("offers Unpin for a pinned pane and Pin for any other", () => {
        expect(pinMenuItems("a")[0].label).toBe("Unpin from window");
        expect(pinMenuItems("b")[0].label).toBe("Pin to window");
    });
});
