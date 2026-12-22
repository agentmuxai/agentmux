// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one clock behind the marks follows whether anyone is looking (attention.ts): TICKER_MS in use, slower while the
 * window is only watched, no timer at all while it is hidden, and one frame drawn at once when it comes back.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { WATCHING_SLOWDOWN } from "@/app/attention/attention";
import { AsciiSpinner } from "./AsciiSpinner";
import { markHealth, subscribeFrames, TICKER_MS } from "./shared-ticker";

let hidden = false;
let focused = true;
const setWindow = (next: { hidden?: boolean; focused?: boolean }) => {
    if (next.hidden != null) hidden = next.hidden;
    if (next.focused != null) focused = next.focused;
    document.dispatchEvent(new Event("visibilitychange"));
    window.dispatchEvent(new Event(focused ? "focus" : "blur"));
};

describe("the clock follows whether anyone is looking", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        hidden = false;
        focused = true;
        vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
        vi.spyOn(document, "visibilityState", "get").mockImplementation(() => (hidden ? "hidden" : "visible"));
        setWindow({});
    });
    afterEach(() => {
        cleanup();
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("steps every TICKER_MS in use and WATCHING_SLOWDOWN times slower while only watched", () => {
        const seen: number[] = [];
        const stop = subscribeFrames((t) => seen.push(t));
        vi.advanceTimersByTime(TICKER_MS * WATCHING_SLOWDOWN);
        expect(seen).toHaveLength(WATCHING_SLOWDOWN);

        setWindow({ focused: false });
        seen.length = 0;
        vi.advanceTimersByTime(TICKER_MS * WATCHING_SLOWDOWN * 3);
        expect(seen).toHaveLength(3);
        stop();
    });

    it("has no timer at all while the window is hidden, and draws once, at once, on return", () => {
        const seen: number[] = [];
        const stop = subscribeFrames((t) => seen.push(t));
        vi.advanceTimersByTime(TICKER_MS * 2);
        expect(seen).toEqual([1, 2]);

        setWindow({ hidden: true });
        expect(vi.getTimerCount()).toBe(0);
        expect(markHealth()).toMatchObject({ marks: 1, frozen: 0, paused: true });
        vi.advanceTimersByTime(TICKER_MS * 100);
        expect(seen).toEqual([1, 2]);

        setWindow({ hidden: false });
        expect(seen).toEqual([1, 2, 3]);
        expect(markHealth().paused).toBe(false);
        vi.advanceTimersByTime(TICKER_MS);
        expect(seen).toEqual([1, 2, 3, 4]);
        stop();
        expect(vi.getTimerCount()).toBe(0);
    });

    it("starts paused when the first mark mounts in a hidden window, and the spinner still shows a frame", () => {
        setWindow({ hidden: true });
        const view = render(() => <AsciiSpinner />);
        expect(view.container.textContent).not.toBe("");
        expect(vi.getTimerCount()).toBe(0);
        setWindow({ hidden: false });
        expect(vi.getTimerCount()).toBe(1);
    });

    it("leaves no listener or timer behind once the last mark is gone", () => {
        const stop = subscribeFrames(() => {});
        stop();
        setWindow({ hidden: true });
        setWindow({ hidden: false });
        expect(vi.getTimerCount()).toBe(0);
    });
});
