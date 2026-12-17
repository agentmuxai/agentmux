// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The line one theme click writes: its fields, and that a superseded click writes none (spec §6). */

import { afterEach, describe, expect, it, vi } from "vitest";

const frameListeners = vi.hoisted(() => new Set<(frame: unknown) => void>());
vi.mock("./long-frames", async (importOriginal) => {
    const real = await importOriginal<typeof import("./long-frames")>();
    return {
        ...real,
        subscribeLongFrames: (listener: (frame: unknown) => void) => {
            frameListeners.add(listener);
            return () => void frameListeners.delete(listener);
        },
    };
});

import { beginThemeClick, themeTrace } from "./theme-timing";

afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    frameListeners.clear();
});

describe("the theme click-to-paint line", () => {
    it("says the theme, the press to the paint, the apply and the settle", async () => {
        vi.useFakeTimers();
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        const timing = beginThemeClick("omarchy-nord", () => 6);
        timing.applied(2);
        await vi.advanceTimersByTimeAsync(16); // the frame that draws the new theme
        timing.settleStarted();
        timing.settled(3);
        await vi.advanceTimersByTimeAsync(16); // the frame after it starts
        expect(info).toHaveBeenCalledTimes(1);
        expect(info.mock.calls[0][0]).toMatch(
            /^\[perf\] theme click-to-paint theme=omarchy-nord ms=\d+ input-delay-ms=0 apply-ms=2 settle-ms=\d+ settle-task-ms=3 forced-layout-ms=(n\/a|\d+) panes=6$/
        );
    });

    it("writes nothing for a click another one superseded", () => {
        vi.useFakeTimers();
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        const timing = beginThemeClick("omarchy-nord", () => 6);
        timing.applied(1);
        timing.cancel();
        vi.advanceTimersByTime(64);
        expect(info).not.toHaveBeenCalled();
    });

    it("counts a forced layout from a frame that began before the press, clipped to the script work inside the interval", async () => {
        vi.useFakeTimers();
        vi.stubGlobal("PerformanceObserver", { supportedEntryTypes: ["long-animation-frame"] });
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        await vi.advanceTimersByTimeAsync(50);
        const press = performance.now();
        const timing = beginThemeClick("omarchy-nord", () => 6);
        const frameStart = press - 20;
        frameListeners.forEach((listener) =>
            listener({
                startTime: frameStart,
                duration: 80,
                scripts: [
                    // A script that ran before the press is not counted.
                    { startTime: frameStart, duration: 10, forcedStyleAndLayoutDuration: 99 },
                    // The click's own script starts after the press and forces 7.4 ms of layout.
                    { startTime: press + 2, duration: 20, forcedStyleAndLayoutDuration: 7.4 },
                    // A script straddling the press is counted only by its share inside the interval.
                    { startTime: press - 5, duration: 15, forcedStyleAndLayoutDuration: 10 },
                ],
            })
        );
        timing.applied(1);
        await vi.advanceTimersByTimeAsync(16);
        timing.settleStarted();
        timing.settled(1);
        await vi.advanceTimersByTimeAsync(16);
        expect(info).toHaveBeenCalledTimes(1);
        expect(themeTrace().at(-1)?.forcedLayoutMs).toBeCloseTo(7.4 + 10 * (10 / 15));
    });
});
