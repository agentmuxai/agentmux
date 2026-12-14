// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Dock Left / Dock Right from the chord or the palette act on the showing tab's focused pane, so they do nothing while the
 * person works in a pinned pane drawn over another tab (the pane menu does not offer them there either).
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

const { g, pinned } = vi.hoisted(() => ({
    g: { dockFocusedToSide: vi.fn(() => true), model: { id: "showing-tab" } },
    pinned: { overAnotherTab: false },
}));

vi.mock("@/app/store/pin-focus", () => ({ inPinnedPaneOverAnotherTab: () => pinned.overAnotherTab }));
vi.mock("@/layout/lib/layoutKeyboard", () => ({ dockFocusedToSide: g.dockFocusedToSide }));
vi.mock("@/layout/index", () => ({ getLayoutModelForStaticTab: () => g.model }));
vi.mock("@/app/store/block-layout-actions", () => ({}));
vi.mock("@/app/store/global", () => ({ getSettingsKeyAtom: () => () => undefined, MOS: {} }));

import { dockFocusedPane } from "./keymodel-blockcreate";

beforeEach(() => {
    vi.clearAllMocks();
    pinned.overAnotherTab = false;
});

describe("dockFocusedPane", () => {
    it("docks the showing tab's focused pane to the side asked for", () => {
        expect(dockFocusedPane("left")).toBe(true);
        expect(dockFocusedPane("right")).toBe(true);
        expect(g.dockFocusedToSide.mock.calls).toEqual([
            [g.model, "left"],
            [g.model, "right"],
        ]);
    });

    it("moves nothing, and still handles the key, while the person works in a pinned pane over another tab", () => {
        pinned.overAnotherTab = true;
        expect(dockFocusedPane("left")).toBe(true);
        expect(dockFocusedPane("right")).toBe(true);
        expect(g.dockFocusedToSide).not.toHaveBeenCalled();
    });
});
