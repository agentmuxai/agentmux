// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { tabContentReady } from "@/app/store/pane-content-holds";
import { AgentDormancyProvider } from "../agent-dormancy";
import { SHOW_COVER_MAX_MS, useSettleOnShow, type ShowCoverDeps } from "./settle-on-show";

// A pane left mounted with its cover up would still be counted by the next test.
afterEach(cleanup);

function mount(following: boolean, dormantAtMount = true) {
    const [dormant, setDormant] = createSignal(dormantAtMount);
    const flow = { settleOnShow: vi.fn() };
    const Probe = () => {
        useSettleOnShow(flow, () => following);
        return null;
    };
    render(() => (
        <AgentDormancyProvider dormant={dormant}>
            <Probe />
        </AgentDormancyProvider>
    ));
    return { flow, setDormant };
}

// SPEC_AGENT_PANE_NO_CATCH_UP_MOTION_2026_10_15.md §3.1.
describe("useSettleOnShow", () => {
    it("settles when a following pane is shown again", () => {
        const { flow, setDormant } = mount(true);
        expect(flow.settleOnShow).not.toHaveBeenCalled(); // not at mount
        setDormant(false);
        expect(flow.settleOnShow).toHaveBeenCalledTimes(1);
        setDormant(true); // hidden: nothing
        expect(flow.settleOnShow).toHaveBeenCalledTimes(1);
        setDormant(false);
        expect(flow.settleOnShow).toHaveBeenCalledTimes(2);
    });

    it("tells the flow when the pane is hidden and shown, so a hidden pane's follower and observer can rest", () => {
        const [dormant, setDormant] = createSignal(true);
        const flow = { settleOnShow: vi.fn(), setHidden: vi.fn() };
        const Probe = () => {
            useSettleOnShow(flow, () => true);
            return null;
        };
        render(() => (
            <AgentDormancyProvider dormant={dormant}>
                <Probe />
            </AgentDormancyProvider>
        ));
        expect(flow.setHidden).toHaveBeenLastCalledWith(true); // hidden from the start
        setDormant(false);
        expect(flow.setHidden).toHaveBeenLastCalledWith(false);
        // It is shown before it settles, so settling is not itself held back.
        expect(flow.setHidden.mock.invocationCallOrder.at(-1)!).toBeLessThan(flow.settleOnShow.mock.invocationCallOrder[0]);
        setDormant(true);
        expect(flow.setHidden).toHaveBeenLastCalledWith(true);
    });

    it("leaves a pane the user scrolled up alone", () => {
        const { flow, setDormant } = mount(false);
        setDormant(false);
        expect(flow.settleOnShow).not.toHaveBeenCalled();
    });

    it("does nothing without a one-way flow", () => {
        expect(() => render(() => <AgentDormancyProvider dormant={() => false}>{(() => { useSettleOnShow(null, () => true); return null; })()}</AgentDormancyProvider>)).not.toThrow();
    });
});

// `window:lighttabshow`: the show's layout reads wait for the shown frame, only for a pane that is still at its bottom.
describe("useSettleOnShow with the light show", () => {
    function mountLight(light: boolean, withCover = true) {
        const [dormant, setDormant] = createSignal(false);
        const [changes, setChanges] = createSignal(0);
        const flow = { settleOnShow: vi.fn() };
        const deps: ShowCoverDeps = {
            frame: () => 0,
            cancelFrame: () => {},
            now: () => 0,
            observer: () => null,
            light: () => light,
        };
        const Probe = () => {
            useSettleOnShow(flow, () => true, withCover ? { changes, observe: () => [] } : undefined, deps);
            return null;
        };
        render(() => (
            <AgentDormancyProvider dormant={dormant}>
                <Probe />
            </AgentDormancyProvider>
        ));
        return { flow, setDormant, setChanges };
    }

    it("defers the reads when the transcript is what it was when hidden", () => {
        const p = mountLight(true);
        p.setDormant(true);
        p.setDormant(false);
        expect(p.flow.settleOnShow).toHaveBeenLastCalledWith({ deferReads: true });
    });

    it("keeps the reads in the show's task when the transcript changed while hidden", () => {
        const p = mountLight(true);
        p.setDormant(true);
        p.setChanges(1);
        p.setDormant(false);
        expect(p.flow.settleOnShow).toHaveBeenLastCalledWith({ deferReads: false });
    });

    it("keeps the reads in the show's task when the setting is off", () => {
        const p = mountLight(false);
        p.setDormant(true);
        p.setDormant(false);
        expect(p.flow.settleOnShow).toHaveBeenLastCalledWith({ deferReads: false });
    });

    it("keeps the reads in the show's task for a pane with no cover to tell what changed", () => {
        const p = mountLight(true, false);
        p.setDormant(true);
        p.setDormant(false);
        expect(p.flow.settleOnShow).toHaveBeenLastCalledWith({ deferReads: false });
    });
});

/** A pane with a cover, driven frame by frame. */
function mountCovered(following = true) {
    const [dormant, setDormant] = createSignal(false);
    const [changes, setChanges] = createSignal(0);
    const frames: (() => void)[] = [];
    let now = 0;
    let onResize: (() => void) | null = null;
    const observed: Element[] = [];
    const deps: ShowCoverDeps = {
        frame: (cb) => frames.push(cb),
        cancelFrame: (id) => {
            frames[id - 1] = () => {};
        },
        now: () => now,
        observer: (cb) => {
            onResize = cb;
            return { observe: (el) => observed.push(el), disconnect: () => (onResize = null) };
        },
    };
    let covered!: () => boolean;
    const lifts: [string, number, number][] = [];
    const el = document.createElement("div");
    const Probe = () => {
        covered = useSettleOnShow(
            { settleOnShow: vi.fn() },
            () => following,
            { changes, observe: () => [el, undefined], onLift: (why, n, ms) => lifts.push([why, n, ms]) },
            deps,
        );
        return null;
    };
    render(() => (
        <AgentDormancyProvider dormant={dormant}>
            <Probe />
        </AgentDormancyProvider>
    ));
    let ran = 0;
    /** Runs the next frame: its check, then (when `resized`) its layout's resize report. */
    const frame = (ms: number, resized = false) => {
        now += ms;
        frames[ran++]?.();
        if (resized) onResize?.();
    };
    return { covered: () => covered(), setDormant, setChanges, frame, observed, lifts, observing: () => onResize != null };
}

// SPEC_AGENT_PANE_NO_CATCH_UP_MOTION_2026_10_15.md §3.7.
describe("useSettleOnShow's cover", () => {
    it("holds a show while it is up, so a restore's cover over the tab waits for it", () => {
        const settled = () => tabContentReady([], new Set(), true);
        const p = mountCovered();
        p.setDormant(true);
        p.setChanges(1);
        expect(settled()).toBe(true);
        p.setDormant(false);
        expect(settled()).toBe(false);
        // A window-tab switch does not wait for it.
        expect(tabContentReady([], new Set(), false)).toBe(true);
        for (let i = 0; i < 6 && p.covered(); i++) p.frame(16);
        expect(p.covered()).toBe(false);
        expect(settled()).toBe(true);
        // Hidden again before it lifted: the hold goes with the cover.
        p.setDormant(true);
        p.setChanges(2);
        p.setDormant(false);
        p.setDormant(true);
        expect(settled()).toBe(true);
    });

    it("covers a pane shown with content it got while hidden until its size holds still", () => {
        const p = mountCovered();
        p.setDormant(true);
        p.setChanges(1); // output while hidden
        p.setDormant(false);
        expect(p.covered()).toBe(true);
        expect(p.observed.length).toBe(1);
        // Each frame's check sees the previous frame's layout.
        p.frame(300, true); // the first frame: long, and the content resizes
        p.frame(16, true); // a second stage
        p.frame(16); // laid out still
        expect(p.covered()).toBe(true);
        p.frame(16); // laid out still twice
        expect(p.covered()).toBe(true);
        p.frame(16); // shown in this frame
        expect(p.covered()).toBe(false);
        expect(p.observing()).toBe(false);
    });

    it("shows a pane with nothing new at once", () => {
        const p = mountCovered();
        p.setDormant(true);
        p.setDormant(false);
        expect(p.covered()).toBe(false);
    });

    it("lifts after SHOW_COVER_MAX_MS from the first frame even while content keeps resizing", () => {
        const p = mountCovered();
        p.setDormant(true);
        p.setChanges(1);
        p.setDormant(false);
        p.frame(500, true); // the time before the first frame doesn't count
        let elapsed = 0;
        while (p.covered() && elapsed < 1000) {
            p.frame(16, true);
            elapsed += 16;
        }
        expect(elapsed).toBeGreaterThanOrEqual(SHOW_COVER_MAX_MS);
        expect(elapsed).toBeLessThan(SHOW_COVER_MAX_MS + 16);
    });

    it("says which way a cover lifted: held still, or the cap", () => {
        const p = mountCovered();
        p.setDormant(true);
        p.setChanges(1);
        p.setDormant(false);
        p.frame(0, true);
        for (let i = 0; i < 40 && p.covered(); i++) p.frame(16, true);
        expect(p.lifts.map((l) => l[0])).toEqual(["cap"]);

        const q = mountCovered();
        q.setDormant(true);
        q.setChanges(1);
        q.setDormant(false);
        q.frame(0, true);
        q.frame(16);
        q.frame(16);
        q.frame(16);
        expect(q.lifts.map((l) => l[0])).toEqual(["still"]);
    });

    it("never covers a pane the user scrolled up", () => {
        const p = mountCovered(false);
        p.setDormant(true);
        p.setChanges(1);
        p.setDormant(false);
        expect(p.covered()).toBe(false);
    });

    it("lets go when the pane is hidden again while covered", () => {
        const p = mountCovered();
        p.setDormant(true);
        p.setChanges(1);
        p.setDormant(false);
        expect(p.covered()).toBe(true);
        p.setDormant(true);
        expect(p.covered()).toBe(false);
        expect(p.observing()).toBe(false);
    });
});
