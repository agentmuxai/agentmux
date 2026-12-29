// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
    afterPaint,
    formatInstantLine,
    instantTrace,
    INSTANT_FIRST_PAINT_MS,
    INSTANT_WORST_FRAME_MS,
    startInstant,
    type InstantClock,
} from "./instant-path";

const BUDGET = { firstPaintMs: INSTANT_FIRST_PAINT_MS, worstFrameMs: INSTANT_WORST_FRAME_MS };

/** A clock whose frames the test draws: each `frame(ms)` advances it and runs the callbacks asked for before. */
function fakeClock() {
    let now = 1000;
    let queue: (() => void)[] = [];
    const timeouts: { at: number; cb: () => void }[] = [];
    const clock: InstantClock = {
        now: () => now,
        raf: (cb) => void queue.push(cb),
        timeout: (cb, ms) => void timeouts.push({ at: now + ms, cb }),
    };
    return {
        clock,
        advance: (ms: number) => void (now += ms),
        frame: (ms: number) => {
            now += ms;
            const run = queue;
            queue = [];
            run.forEach((cb) => cb());
        },
    };
}

describe("afterPaint", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        vi.stubGlobal("MessageChannel", undefined);
    });
    afterEach(() => {
        vi.useRealTimers();
        vi.unstubAllGlobals();
    });

    it("runs after the frame's callbacks, in the order asked for, and not before", () => {
        const frames: (() => void)[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: () => void) => frames.push(cb));
        vi.stubGlobal("cancelAnimationFrame", () => {});
        const order: string[] = [];
        afterPaint(() => order.push("first"));
        afterPaint(() => order.push("second"));
        expect(order).toEqual([]);
        frames.forEach((cb) => cb());
        expect(order).toEqual([]);
        vi.advanceTimersByTime(0);
        expect(order).toEqual(["first", "second"]);
    });

    it("runs from a timer when no frame comes (a hidden window), once and in the order asked for", () => {
        const frames: (() => void)[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: () => void) => frames.push(cb));
        vi.stubGlobal("cancelAnimationFrame", () => {});
        const order: string[] = [];
        afterPaint(() => order.push("first"));
        afterPaint(() => order.push("second"));
        const cancel = afterPaint(() => order.push("cancelled"));
        cancel();
        vi.advanceTimersByTime(249);
        expect(order).toEqual([]);
        vi.advanceTimersByTime(1);
        expect(order).toEqual(["first", "second"]);
        // The frames that come once the window is shown again run nothing a second time.
        frames.forEach((cb) => cb());
        vi.advanceTimersByTime(1000);
        expect(order).toEqual(["first", "second"]);
    });

    it("can be cancelled before it runs", () => {
        const frames: (() => void)[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: () => void) => frames.push(cb));
        vi.stubGlobal("cancelAnimationFrame", () => {});
        const ran = vi.fn();
        const cancel = afterPaint(ran);
        frames.forEach((cb) => cb());
        cancel();
        vi.advanceTimersByTime(0);
        expect(ran).not.toHaveBeenCalled();
    });

    it("runs on the next task where there are no frames", () => {
        vi.stubGlobal("requestAnimationFrame", undefined);
        const ran = vi.fn();
        afterPaint(ran);
        expect(ran).not.toHaveBeenCalled();
        vi.advanceTimersByTime(0);
        expect(ran).toHaveBeenCalledTimes(1);
    });
});

describe("the timed gesture", () => {
    const info = vi.spyOn(console, "info").mockImplementation(() => {});
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    beforeEach(() => {
        info.mockClear();
        warn.mockClear();
    });

    /** Presses at the clock's now, runs a handler of `handlerMs`, draws the result and then the 300 ms of watch. */
    function run(opts: { handlerMs: number; paintMs: number; busyFrameMs?: number; quiet?: boolean; pressedBefore?: number }) {
        const t = fakeClock();
        const pressedAt = t.clock.now() - (opts.pressedBefore ?? 0);
        const timing = startInstant("palette", "open", BUDGET, { clock: t.clock, pressedAt, quiet: opts.quiet, extra: () => ({ items: 94 }) });
        t.advance(opts.handlerMs);
        timing.handlerDone();
        t.frame(opts.paintMs); // the first frame
        t.frame(16); // the second, which is the one the result is drawn in
        for (let i = 0; i < 40; i++) t.frame(i === 3 && opts.busyFrameMs ? opts.busyFrameMs : 16);
    }

    it("says nothing at info level for a quiet gesture, and says one line otherwise", () => {
        run({ handlerMs: 10, paintMs: 10, quiet: true });
        expect(info).not.toHaveBeenCalled();
        run({ handlerMs: 10, paintMs: 10 });
        expect(info).toHaveBeenCalledTimes(1);
        expect(info.mock.calls[0][0]).toMatch(
            /^\[perf\] palette click-to-paint action=open ms=\d+ input-delay-ms=0 handler-ms=10 worst-frame-ms=\d+ items=94 to-frame-ms=\d+ frame-ms=\d+$/
        );
        expect(warn).not.toHaveBeenCalled();
    });

    it("says where the time after the handler went: to the first frame, and in the frame that drew the result", () => {
        run({ handlerMs: 5, paintMs: 300 });
        expect(String(warn.mock.calls[0][0])).toContain("to-frame-ms=300 frame-ms=16");
    });

    it("warns over the first-paint budget and names a slow handler", () => {
        run({ handlerMs: 400, paintMs: 10 });
        expect(warn).toHaveBeenCalledTimes(1);
        expect(String(warn.mock.calls[0][0])).toContain("ms over 100");
        expect(String(warn.mock.calls[0][0])).toContain("the handler was slow");
    });

    it("warns over the worst-frame budget when a frame after the paint was long", () => {
        run({ handlerMs: 5, paintMs: 5, busyFrameMs: 120 });
        expect(String(warn.mock.calls[0][0])).toContain("worst-frame-ms over 50");
    });

    it("blames a busy page when the press waited before the handler ran", () => {
        run({ handlerMs: 5, paintMs: 5, pressedBefore: 300 });
        expect(String(warn.mock.calls[0][0])).toContain("the page was busy when the press came");
    });

    it("keeps the last samples in a ring, even the quiet ones", () => {
        const before = instantTrace().length;
        run({ handlerMs: 5, paintMs: 5, quiet: true });
        expect(instantTrace().length).toBe(Math.min(before + 1, 50));
        expect(instantTrace().at(-1)).toMatchObject({ surface: "palette", action: "open" });
    });
});

describe("formatInstantLine", () => {
    it("writes the fields in the order the control path's line has them, then the surface's own", () => {
        expect(
            formatInstantLine({ surface: "palette", action: "keystroke", ms: 8.6, inputDelayMs: 0.4, handlerMs: 3.2, worstFrameMs: 17, extra: { items: 94, matches: 3 } })
        ).toBe("[perf] palette click-to-paint action=keystroke ms=9 input-delay-ms=0 handler-ms=3 worst-frame-ms=17 items=94 matches=3");
    });
});
