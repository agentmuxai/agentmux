// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

const [turnOpen, setTurnOpen] = createSignal(false);
const [pinned, setPinned] = createSignal(false);
const h = vi.hoisted(() => ({ tabDisplayedForTurns: null as (() => boolean) | null, giveBlockFocus: vi.fn() }));

vi.mock("./mount-turns", () => ({
    useBodyTurn: (_tabId: string | null, displayed: () => boolean) => {
        h.tabDisplayedForTurns = displayed;
        return () => turnOpen();
    },
}));
vi.mock("./pane-tab-visibility", () => ({ usePaneTabVisibility: () => () => "active" }));
vi.mock("@/app/workspace/window-tab-visibility", () => ({ useWindowTabId: () => "t1" }));
vi.mock("@/app/store/focusManager", () => ({ giveBlockFocus: h.giveBlockFocus }));
vi.mock("@/app/store/pin-state", () => ({ paneIsPinned: () => pinned() }));

import type { PaneReadiness } from "@/app/store/pane-readiness";
import { useBlockBodyTurn } from "./block-body-turn";

const frames: FrameRequestCallback[] = [];
vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));

function mount(tabDisplayed: () => boolean, preview = false) {
    const release = vi.fn();
    const readiness = { gate: vi.fn(() => release) } as unknown as PaneReadiness;
    let open!: () => boolean;
    const dispose = createRoot((d) => {
        open = useBlockBodyTurn({ blockId: "b1", isFocused: () => true }, readiness, tabDisplayed, preview);
        return d;
    });
    return { open, release, gate: (readiness as unknown as { gate: ReturnType<typeof vi.fn> }).gate, dispose };
}

beforeEach(() => {
    setTurnOpen(false);
    setPinned(false);
    h.tabDisplayedForTurns = null;
    h.giveBlockFocus.mockClear();
    frames.length = 0;
});

describe("useBlockBodyTurn", () => {
    it("waits for its tab's turn, holding the pane's cover, and opens with it", () => {
        const t = mount(() => false);
        expect(t.open()).toBe(false);
        expect(t.gate).toHaveBeenCalledWith("tab-turn");
        setTurnOpen(true);
        expect(t.open()).toBe(true);
        t.dispose();
    });

    it("opens a pinned pane's body at once in a tab that was never displayed, with no cover held", () => {
        setPinned(true);
        // What the pane is told: "displayed", because it is on screen in the pin layer.
        const t = mount(() => true);
        expect(t.open()).toBe(true);
        expect(t.gate).not.toHaveBeenCalled();
        t.dispose();
    });

    it("keeps a pinned pane out of its tab's turns: for them its tab is not displayed", () => {
        setPinned(true);
        const t = mount(() => true);
        expect(h.tabDisplayedForTurns!()).toBe(false);
        setPinned(false);
        expect(h.tabDisplayedForTurns!()).toBe(true);
        t.dispose();
    });

    it("opens a waiting pane's body when the pane is pinned", () => {
        const t = mount(() => false);
        expect(t.open()).toBe(false);
        setPinned(true);
        expect(t.open()).toBe(true);
        t.dispose();
    });

    it("never makes a drag preview wait, pinned or not", () => {
        setPinned(true);
        const t = mount(() => false, true);
        expect(t.open()).toBe(true);
        expect(h.tabDisplayedForTurns).toBeNull();
        t.dispose();
    });
});
