// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// measure-scheduler.ts: the looks that keep a strip's chrome current share one frame and run in a fixed order.
// The second half mounts the real step measure, edge fades and reveal on one strip and counts the frames they ask for.

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/motion/motion", () => ({ scaledMs: (ms: number) => ms, shouldReduceMotion: () => true }));

import { gestureSource } from "@/app/drag/gesture";
import { MEASURE_FADE, MEASURE_REVEAL, MEASURE_STEP, measureTask } from "./measure-scheduler";
import { createStripSteps } from "./pane-tab-strip-steps";
import { createScrollEdges } from "./scroll-edges";
import { createStripReveal } from "./strip-reveal-controller";

// Animation frames, run on demand, and how many were asked for.
let frames = new Map<number, FrameRequestCallback>();
let nextFrame = 1;
let asked = 0;
let cancelled = 0;
/** Runs the frames that are pending now; looks they ask for wait for the next call. */
function frame(): void {
    const batch = [...frames.values()];
    frames = new Map();
    for (const cb of batch) cb(0);
}

const undo: (() => void)[] = [];

beforeEach(() => {
    frames = new Map();
    nextFrame = 1;
    asked = 0;
    cancelled = 0;
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
        asked++;
        frames.set(nextFrame, cb);
        return nextFrame++;
    });
    vi.stubGlobal("cancelAnimationFrame", (id: number) => {
        if (frames.delete(id)) cancelled++;
    });
});

afterEach(() => {
    for (const stop of undo.splice(0)) stop();
    vi.unstubAllGlobals();
    document.body.replaceChildren();
});

/** A look that writes `name` to `log` when it runs. */
function lookOf(log: string[], name: string, phase: 0 | 1 | 2, opts?: { afterSplitterDrag?: boolean }) {
    const task = measureTask(phase, () => void log.push(name), opts);
    undo.push(() => task.cancel());
    return task;
}

describe("looks in one frame", () => {
    it("ask for one frame however many there are, and run step, fade, reveal in that order", () => {
        const log: string[] = [];
        lookOf(log, "reveal", MEASURE_REVEAL).request();
        lookOf(log, "fade", MEASURE_FADE).request();
        lookOf(log, "step", MEASURE_STEP).request();
        expect(asked).toBe(1);
        expect(log).toEqual([]);
        frame();
        expect(log).toEqual(["step", "fade", "reveal"]);
        expect(asked).toBe(1);
    });

    it("run in the order they were asked for within a phase, each once however often it was asked", () => {
        const log: string[] = [];
        const b = lookOf(log, "b", MEASURE_FADE);
        const a = lookOf(log, "a", MEASURE_FADE);
        b.request();
        a.request();
        b.request();
        frame();
        expect(log).toEqual(["b", "a"]);
        frame();
        expect(log).toEqual(["b", "a"]);
    });

    it("wait for the next frame when asked for while a frame runs, whatever their phase", () => {
        const log: string[] = [];
        const reveal = lookOf(log, "reveal", MEASURE_REVEAL);
        const step = measureTask(MEASURE_STEP, () => {
            log.push("step");
            if (log.length === 1) {
                step.request();
                reveal.request();
            }
        });
        undo.push(() => step.cancel());
        step.request();
        frame();
        expect(log).toEqual(["step"]);
        expect(asked).toBe(2);
        frame();
        expect(log).toEqual(["step", "step", "reveal"]);
    });

    it("do not run once taken back, and the frame goes with the last of them", () => {
        const log: string[] = [];
        const a = lookOf(log, "a", MEASURE_STEP);
        const b = lookOf(log, "b", MEASURE_FADE);
        a.request();
        b.request();
        a.cancel();
        expect(cancelled).toBe(0);
        b.cancel();
        expect(cancelled).toBe(1);
        frame();
        expect(log).toEqual([]);
        // A new one asks for a frame of its own again.
        b.request();
        expect(asked).toBe(2);
        frame();
        expect(log).toEqual(["b"]);
    });

    it("do not run when an earlier look of the same frame takes them back", () => {
        const log: string[] = [];
        const reveal = lookOf(log, "reveal", MEASURE_REVEAL);
        const step = measureTask(MEASURE_STEP, () => {
            log.push("step");
            reveal.cancel();
        });
        undo.push(() => step.cancel());
        reveal.request();
        step.request();
        frame();
        expect(log).toEqual(["step"]);
    });

    it("go on after one that throws, and the error is still reported", () => {
        const log: string[] = [];
        const reported: unknown[] = [];
        vi.stubGlobal("queueMicrotask", (cb: () => void) => {
            try {
                cb();
            } catch (e) {
                reported.push(e);
            }
        });
        const bad = measureTask(MEASURE_STEP, () => {
            throw new Error("a look failed");
        });
        undo.push(() => bad.cancel());
        bad.request();
        lookOf(log, "fade", MEASURE_FADE).request();
        frame();
        expect(log).toEqual(["fade"]);
        expect(reported).toHaveLength(1);
    });
});

describe("a look that waits for a pane border drag", () => {
    it("asks for no frame while the border is dragged, and runs once when the drag ends", () => {
        const log: string[] = [];
        const [dragging, setDragging] = createSignal(false);
        undo.push(gestureSource("splitter", dragging));
        const step = lookOf(log, "step", MEASURE_STEP, { afterSplitterDrag: true });
        const fade = lookOf(log, "fade", MEASURE_FADE);

        setDragging(true);
        step.request();
        step.request();
        expect(asked).toBe(0);
        // A look that does not wait runs through the drag as before.
        fade.request();
        frame();
        expect(log).toEqual(["fade"]);

        setDragging(false);
        expect(asked).toBe(2);
        frame();
        expect(log).toEqual(["fade", "step"]);
    });

    it("does not run after the drag when it was taken back during it", () => {
        const log: string[] = [];
        const [dragging, setDragging] = createSignal(true);
        undo.push(gestureSource("splitter", dragging));
        const step = lookOf(log, "step", MEASURE_STEP, { afterSplitterDrag: true });
        step.request();
        step.cancel();
        setDragging(false);
        frame();
        expect(log).toEqual([]);
        expect(asked).toBe(0);
    });

    it("runs in the next frame as any look does when no border is dragged", () => {
        const log: string[] = [];
        lookOf(log, "step", MEASURE_STEP, { afterSplitterDrag: true }).request();
        expect(asked).toBe(1);
        frame();
        expect(log).toEqual(["step"]);
    });
});

describe("a strip's step, fades and reveal", () => {
    /** A strip of `n` tabs in a parent, with the three looks mounted on it. Each says its name when it reads the strip. */
    function mount(n: number) {
        const parent = document.createElement("div");
        const strip = document.createElement("div");
        strip.className = "pane-tab-strip";
        for (let i = 0; i < n; i++) {
            const tab = document.createElement("div");
            tab.className = "pane-tab";
            tab.dataset.tabId = `t${i}`;
            strip.append(tab);
        }
        parent.append(strip);
        document.body.append(parent);
        const log: string[] = [];
        let live = false;
        const says = <T,>(name: string, value: () => T) => () => {
            if (live) log.push(name);
            return value();
        };
        const [count, setCount] = createSignal(n);
        const [active] = createSignal("t0");
        const dispose = createRoot((off) => {
            createStripSteps({ strip: says("step", () => strip), tabCount: count, zoom: () => 1, revision: () => 0 });
            const edges = createScrollEdges(() => strip, says("fade", () => strip.firstElementChild as HTMLElement));
            const reveal = createStripReveal({
                strip: () => strip,
                activeId: says("reveal", active),
                tabIds: () => Array.from({ length: n }, (_, i) => `t${i}`),
                shown: () => true,
                overflows: () => true,
            });
            Object.assign(mounted, { edges, reveal });
            return off;
        });
        undo.push(dispose);
        return {
            log,
            setCount,
            edges: mounted.edges!,
            reveal: mounted.reveal!,
            /** Lets the mount settle, then starts listening. */
            settle() {
                for (let i = 0; i < 6 && frames.size; i++) frame();
                log.length = 0;
                asked = 0;
                live = true;
            },
        };
    }
    const mounted: { edges?: ReturnType<typeof createScrollEdges>; reveal?: ReturnType<typeof createStripReveal> } = {};

    it("ask for one frame between them when all three wake, and the step runs before the fades, the reveal last", () => {
        const s = mount(4);
        s.settle();
        // Woken in the opposite order, as a tab added to the strip wakes them: the reveal's effect first.
        s.reveal.request("selected");
        s.edges.remeasure();
        s.setCount(5);
        expect(asked).toBe(1);
        frame();
        const first = (name: string) => s.log.indexOf(name);
        expect(first("step")).toBeGreaterThanOrEqual(0);
        expect(first("step")).toBeLessThan(first("fade"));
        expect(s.log.lastIndexOf("fade")).toBeLessThan(first("reveal"));
    });

    it("ask for one frame however often one of them is woken before it", () => {
        const s = mount(3);
        s.settle();
        for (let i = 0; i < 5; i++) {
            s.edges.remeasure();
            s.reveal.request("layout");
        }
        expect(asked).toBe(1);
    });
});
