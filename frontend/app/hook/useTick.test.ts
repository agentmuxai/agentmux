// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/** The shared counter follows whether anyone is looking: it slows while the window is only watched, stops while hidden. */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { tickPeriod, useTick, WATCHING_MIN_TICK_MS } from "./useTick";

let hidden = false;
let focused = true;
const setWindow = (next: { hidden?: boolean; focused?: boolean }) => {
    if (next.hidden != null) hidden = next.hidden;
    if (next.focused != null) focused = next.focused;
    document.dispatchEvent(new Event("visibilitychange"));
    window.dispatchEvent(new Event(focused ? "focus" : "blur"));
};

beforeEach(() => {
    vi.useFakeTimers();
    hidden = false;
    focused = true;
    vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
    vi.spyOn(document, "visibilityState", "get").mockImplementation(() => (hidden ? "hidden" : "visible"));
    setWindow({});
});

afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
});

describe("tickPeriod", () => {
    it("keeps the period in use, no faster than the slow step while watched, and none while away", () => {
        expect(tickPeriod(1000, "active")).toBe(1000);
        expect(tickPeriod(1000, "watching")).toBe(WATCHING_MIN_TICK_MS);
        expect(tickPeriod(60_000, "watching")).toBe(60_000);
        expect(tickPeriod(1000, "away")).toBeNull();
    });
});

describe("useTick", () => {
    it("ticks every period in use and shares one timer between callers", () => {
        createRoot((dispose) => {
            const a = useTick(1000);
            const b = useTick(1000);
            expect(a).toBe(b);
            expect(vi.getTimerCount()).toBe(1);
            vi.advanceTimersByTime(3000);
            expect(a()).toBe(3);
            dispose();
        });
        expect(vi.getTimerCount()).toBe(0);
    });

    it("steps slowly while watched", () => {
        createRoot((dispose) => {
            const tick = useTick(1000);
            setWindow({ focused: false });
            vi.advanceTimersByTime(WATCHING_MIN_TICK_MS * 3);
            expect(tick()).toBe(3);
            dispose();
        });
    });

    it("stops while the window is hidden and ticks once on return, not once for every period missed", () => {
        createRoot((dispose) => {
            const tick = useTick(1000);
            vi.advanceTimersByTime(2000);
            expect(tick()).toBe(2);

            setWindow({ hidden: true });
            expect(vi.getTimerCount()).toBe(0);
            vi.advanceTimersByTime(3_600_000);
            expect(tick()).toBe(2);

            setWindow({ hidden: false });
            expect(tick()).toBe(3);
            vi.advanceTimersByTime(1000);
            expect(tick()).toBe(4);
            dispose();
        });
    });

    it("keeps its next tick when focus changes and the period does not (a minute counter is not starved)", () => {
        createRoot((dispose) => {
            const tick = useTick(60_000);
            // Switching windows every 30 s must not push the minute tick back each time.
            for (let i = 0; i < 4; i++) {
                vi.advanceTimersByTime(30_000);
                setWindow({ focused: i % 2 === 1 });
            }
            expect(tick()).toBe(2);
            dispose();
        });
    });

    it("starts without a timer in a hidden window and starts one when it is back", () => {
        setWindow({ hidden: true });
        createRoot((dispose) => {
            const tick = useTick(1000);
            expect(vi.getTimerCount()).toBe(0);
            setWindow({ hidden: false });
            expect(vi.getTimerCount()).toBe(1);
            expect(tick()).toBe(1);
            dispose();
        });
    });
});
