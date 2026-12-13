// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
    __resetTabSwitchCover,
    beginTabSwitchCover,
    noteTabSwitchCoverPainted,
    revealTabSwitchCover,
    TAB_SWITCH_COVER_CAP_MS,
    TAB_SWITCH_COVER_CREATION_CAP_MS,
    TAB_SWITCH_COVER_FADE_MS,
    tabSwitchCover,
    tabSwitchCoverHoldsPanes,
} from "./tab-switch-cover";

describe("the tab-switch cover", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        __resetTabSwitchCover();
    });
    afterEach(() => {
        __resetTabSwitchCover();
        vi.useRealTimers();
    });

    it("goes up covered for the tab the switch is going to, and holds the browser panes", () => {
        const gen = beginTabSwitchCover("tab-2");
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: "tab-2", gen });
        expect(tabSwitchCoverHoldsPanes()).toBe(true);
    });

    it("fades out when the switch lands, and is gone once the fade is over", () => {
        const gen = beginTabSwitchCover("tab-2");
        noteTabSwitchCoverPainted(gen);
        revealTabSwitchCover(gen);
        expect(tabSwitchCover().phase).toBe("fading");
        // The panes stay hidden through the fade: the reveal is the cover going, not the frame behind it.
        expect(tabSwitchCoverHoldsPanes()).toBe(true);
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS);
        expect(tabSwitchCover().phase).toBe("fading");
        vi.advanceTimersByTime(100);
        expect(tabSwitchCover()).toMatchObject({ phase: "hidden", target: null });
        expect(tabSwitchCoverHoldsPanes()).toBe(false);
    });

    it("waits for the cover to paint before it fades: a cover nobody saw must not fade", () => {
        const gen = beginTabSwitchCover("tab-2");
        revealTabSwitchCover(gen);
        // The switch settled before the host had cut the panes and the cover painted.
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: "tab-2" });
        noteTabSwitchCoverPainted(gen);
        expect(tabSwitchCover().phase).toBe("fading");
    });

    it("does not fade a newer cover on an older switch's pending reveal", () => {
        const first = beginTabSwitchCover("tab-2");
        revealTabSwitchCover(first);
        const second = beginTabSwitchCover("tab-3");
        noteTabSwitchCoverPainted(second);
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: "tab-3", gen: second });
    });

    it("ignores a settled wait from an older switch", () => {
        const first = beginTabSwitchCover("tab-2");
        const second = beginTabSwitchCover("tab-3");
        revealTabSwitchCover(first);
        noteTabSwitchCoverPainted(second);
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: "tab-3", gen: second });
    });

    it("ignores a paint report from a switch that has been replaced", () => {
        const first = beginTabSwitchCover("tab-2");
        const second = beginTabSwitchCover("tab-3");
        revealTabSwitchCover(second);
        // The component reports painted a couple of frames later, so the replaced switch's report can land after the
        // re-arm: it must not stand in for the new cover's paint and start its fade unseen.
        noteTabSwitchCoverPainted(first);
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: "tab-3", gen: second });
        noteTabSwitchCoverPainted(second);
        expect(tabSwitchCover().phase).toBe("fading");
    });

    it("stays covered when a switch begins during the fade, and does not let the old fade hide it", () => {
        const first = beginTabSwitchCover("tab-2");
        noteTabSwitchCoverPainted(first);
        revealTabSwitchCover(first);
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS / 2);
        beginTabSwitchCover("tab-3");
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS + 100);
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: "tab-3" });
        expect(tabSwitchCoverHoldsPanes()).toBe(true);
    });

    it("reveals by itself when the tab never settles: a stuck pane must not hold the cover", () => {
        beginTabSwitchCover("tab-2");
        vi.advanceTimersByTime(TAB_SWITCH_COVER_CAP_MS);
        expect(tabSwitchCover().phase).toBe("fading");
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS + 100);
        expect(tabSwitchCover().phase).toBe("hidden");
    });

    it("ends a cover that never painted: the cap is the store's own promise", () => {
        beginTabSwitchCover("tab-2");
        // No component ever reported a paint (no workspace mounted), so the reveal waits for a paint that cannot come.
        vi.advanceTimersByTime(TAB_SWITCH_COVER_CAP_MS);
        expect(tabSwitchCover().phase).toBe("fading");
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS + 100);
        expect(tabSwitchCover().phase).toBe("hidden");
    });

    it("does not reveal an older switch's cover when the cap of that switch fires", () => {
        const first = beginTabSwitchCover("tab-2");
        beginTabSwitchCover("tab-3");
        vi.advanceTimersByTime(TAB_SWITCH_COVER_CAP_MS);
        // The cap of the first switch was cleared when the second began; only the current one can lift the cover.
        expect(tabSwitchCover()).toMatchObject({ phase: "fading", target: "tab-3" });
        expect(first).toBeLessThan(tabSwitchCover().gen);
    });

    it("answers a new tab's gesture before the tab has an id, and outlasts a switch's cap while it is built hidden", () => {
        const gen = beginTabSwitchCover(null);
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: null, gen });
        expect(tabSwitchCoverHoldsPanes()).toBe(true);
        // The tab is made and its preset built (up to ~2 s) before it is activated: the cover still holds.
        vi.advanceTimersByTime(TAB_SWITCH_COVER_CAP_MS + 500);
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: null });
        // Activation re-arms it with the real id, and the switch's own reveal ends it.
        const armed = beginTabSwitchCover("tab-new");
        noteTabSwitchCoverPainted(armed);
        revealTabSwitchCover(armed);
        expect(tabSwitchCover()).toMatchObject({ phase: "fading", target: "tab-new" });
        // An old creation's reveal cannot lift the armed cover.
        revealTabSwitchCover(gen);
        expect(tabSwitchCover().phase).toBe("fading");
    });

    it("does not keep a creation that never finishes black forever", () => {
        beginTabSwitchCover(null);
        vi.advanceTimersByTime(TAB_SWITCH_COVER_CREATION_CAP_MS);
        expect(tabSwitchCover().phase).toBe("fading");
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS + 100);
        expect(tabSwitchCover().phase).toBe("hidden");
    });
});
