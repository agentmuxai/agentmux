// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import { createLongFrameLogger, describeLongFrame, splitFrame, startLongFrameObserver, type LongFrame } from "./long-frames";

afterEach(() => vi.unstubAllGlobals());

const frame = (over: Partial<LongFrame> = {}): LongFrame => ({ startTime: 1000, duration: 180, ...over });

describe("describeLongFrame", () => {
    it("names the slowest scripts, who invoked them and where, and how the frame divides", () => {
        const line = describeLongFrame(
            frame({
                blockingDuration: 130,
                renderStart: 1140,
                styleAndLayoutStart: 1150,
                scripts: [
                    { duration: 20, invokerType: "user-callback", invoker: "setTimeout" },
                    {
                        duration: 98.4,
                        invokerType: "event-listener",
                        invoker: "WebSocket.onmessage",
                        sourceURL: "http://localhost:5173/assets/index-abc123.js?v=1",
                        sourceFunctionName: "handleMessage",
                        sourceCharPosition: 123456,
                    },
                    { duration: 5, invokerType: "classic-script" },
                    { duration: 3 },
                    { duration: 1 },
                ],
            })
        );
        expect(line).toBe(
            "long-frame 180ms (blocking 130ms): scripts 127ms, render 40ms, style+layout 30ms, other 13ms; " +
                "98ms event-listener WebSocket.onmessage handleMessage @ index-abc123.js:123456; " +
                "20ms user-callback setTimeout; 5ms classic-script; +2 more"
        );
    });

    it("says so when no script ran in the frame (a long render)", () => {
        expect(describeLongFrame(frame({ renderStart: 1010, styleAndLayoutStart: 1020 }))).toBe(
            "long-frame 180ms: scripts 0ms, render 170ms, style+layout 160ms, other 10ms; no script"
        );
    });

    it("says how much of the frame was neither a listed script nor rendering", () => {
        // The shape of a stall in a long-lived window: a 6 ms timer, then the thread held for about a minute's
        // worth of frames by something that is not the page's script, then 5 ms of rendering.
        const line = describeLongFrame(
            frame({
                duration: 70,
                blockingDuration: 16,
                renderStart: 1065,
                styleAndLayoutStart: 1065,
                scripts: [{ startTime: 1000, duration: 6, invokerType: "user-callback", invoker: "TimerHandler:setInterval" }],
            })
        );
        expect(line).toBe("long-frame 70ms (blocking 16ms): scripts 6ms, render 5ms, style+layout 5ms, other 59ms; 6ms user-callback TimerHandler:setInterval");
    });

    it("leaves the word out when scripts and rendering account for the frame", () => {
        const line = describeLongFrame(frame({ duration: 100, renderStart: 1060, scripts: [{ startTime: 1000, duration: 58, invoker: "x" }] }));
        expect(line).toBe("long-frame 100ms: scripts 58ms, render 40ms; 58ms x");
    });
});

describe("splitFrame", () => {
    it("counts a script that ran inside the rendering steps once, as script", () => {
        // Rendering began 10 ms in and lasted 90 ms; an 80 ms frame callback ran inside it.
        const f = frame({ duration: 100, renderStart: 1010, scripts: [{ startTime: 1012, duration: 80, invoker: "FrameRequestCallback" }] });
        expect(splitFrame(f)).toEqual({ script: 80, render: 10, other: 10 });
    });

    it("takes a script that does not say when it began as run before rendering", () => {
        const f = frame({ duration: 100, renderStart: 1070, scripts: [{ duration: 50 }] });
        expect(splitFrame(f)).toEqual({ script: 50, render: 30, other: 20 });
    });

    it("gives a frame that never rendered and lists no script wholly to other", () => {
        expect(splitFrame(frame({ duration: 120 }))).toEqual({ script: 0, render: 0, other: 120 });
    });

    it("never goes below zero when the scripts' times add up past the frame", () => {
        const f = frame({ duration: 50, renderStart: 1040, scripts: [{ duration: 45 }, { duration: 30 }] });
        expect(splitFrame(f)).toEqual({ script: 75, render: 10, other: 0 });
    });

    it("shows how much of a script was forced layout", () => {
        const line = describeLongFrame(frame({ scripts: [{ duration: 60, invoker: "rAF", forcedStyleAndLayoutDuration: 44 }] }));
        expect(line).toContain("60ms rAF (forced layout 44ms)");
    });
});

describe("createLongFrameLogger", () => {
    it("logs a few frames a second and counts the rest into the next line", () => {
        let t = 0;
        const lines: string[] = [];
        const log = createLongFrameLogger((l) => lines.push(l), () => t);
        for (let i = 0; i < 9; i++) log(frame());
        expect(lines).toHaveLength(5);
        expect(lines.every((l) => l.startsWith("[perf] long-frame 180ms"))).toBe(true);
        t = 1000;
        log(frame());
        expect(lines).toHaveLength(6);
        expect(lines[5]).toContain("(+4 long frames not logged)");
        t = 1100;
        log(frame());
        expect(lines[6]).not.toContain("not logged");
    });
});

describe("startLongFrameObserver", () => {
    it("does nothing in a runtime without Long Animation Frames", () => {
        vi.stubGlobal("PerformanceObserver", Object.assign(vi.fn(), { supportedEntryTypes: ["longtask"] }));
        expect(startLongFrameObserver()).toBeNull();
    });

    it("logs each frame the runtime reports and stops when asked", () => {
        let deliver: (entries: unknown[]) => void = () => {};
        const disconnect = vi.fn();
        const observe = vi.fn();
        class FakeObserver {
            static supportedEntryTypes = ["long-animation-frame"];
            constructor(cb: (list: { getEntries: () => unknown[] }) => void) {
                deliver = (entries) => cb({ getEntries: () => entries });
            }
            observe = observe;
            disconnect = disconnect;
        }
        vi.stubGlobal("PerformanceObserver", FakeObserver);
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const stop = startLongFrameObserver();
        expect(observe).toHaveBeenCalledWith({ type: "long-animation-frame", buffered: true });
        deliver([frame({ scripts: [{ duration: 90, invoker: "WebSocket.onmessage" }] })]);
        expect(warn).toHaveBeenCalledWith(expect.stringContaining("[perf] long-frame 180ms"));
        stop?.();
        expect(disconnect).toHaveBeenCalled();
        warn.mockRestore();
    });
});
