// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { gestureSource } from "@/app/drag/gesture";
import { __resetTabSwitchCover, beginTabSwitchCover, revealTabSwitchCover } from "@/app/store/tab-switch-cover";
import { createSignal } from "solid-js";
import {
    BACKGROUND_DELAY_MS,
    FRAME_BUDGET_MS,
    HIDDEN_DELAY_MS,
    HIDDEN_DRAIN_MS,
    INPUT_WINDOW_MS,
    INTERACTING_MIN_GAP_MS,
    MAX_HOLD_MS,
    MAX_PANES_PER_FRAME_IDLE,
    MAX_PANES_PER_FRAME_WHILE_INTERACTING,
    MAX_WAIT_MS,
    SLOW_FLUSH_MS,
    STARVATION_MS,
    TYPING_PAUSE_MS,
    type FlushRate,
    __markInputForTests,
    __resetStreamSchedulerForTests,
    cancelStreamFlush,
    hasPendingStreamFlush,
    requestStreamFlush,
    streamSchedulerStats,
} from "./stream-scheduler";

// Manual frames and a controllable clock.
let frames: FrameRequestCallback[] = [];
let clock = 1000;
function frame(): void {
    const due = frames;
    frames = [];
    for (const cb of due) cb(clock);
}

beforeEach(() => {
    frames = [];
    clock = 1000;
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
        frames.push(cb);
        return frames.length;
    });
    vi.stubGlobal("cancelAnimationFrame", () => {
        frames = [];
    });
    vi.spyOn(performance, "now").mockImplementation(() => clock);
    __resetTabSwitchCover();
    __resetStreamSchedulerForTests();
});
afterEach(() => {
    __resetStreamSchedulerForTests();
    __resetTabSwitchCover();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

describe("the tab-switch cover animation gets the frames", () => {
    it("flushes at most one pane a frame behind the opaque cover, none while it fades, and resumes after", () => {
        const order: string[] = [];
        beginTabSwitchCover("tab-2");
        for (const id of ["a", "b", "c"]) requestStreamFlush(id, () => order.push(id));
        frame();
        expect(order).toEqual(["a"]);
        frame();
        expect(order).toEqual(["a", "b"]);
        // The reveal's animation frames: nothing flushes until the cover has left the screen.
        revealTabSwitchCover(1);
        frame();
        expect(order).toEqual(["a", "b"]);
        __resetTabSwitchCover();
        frame();
        expect(order).toEqual(["a", "b", "c"]);
    });

    it("holds a request made during the fade until the cover is gone", () => {
        beginTabSwitchCover("tab-2");
        revealTabSwitchCover(1);
        let flushed = 0;
        requestStreamFlush("a", () => flushed++);
        frame();
        expect(flushed).toBe(0);
        __resetTabSwitchCover();
        frame();
        expect(flushed).toBe(1);
    });
});

describe("the lab's flush counter", () => {
    type Counter = { frames: number; hist: number[] };
    const counter = (): Counter => (globalThis as { __labFrameCounter?: Counter }).__labFrameCounter!;
    const install = (bins = 5): void => {
        (globalThis as { __labFrameCounter?: Counter }).__labFrameCounter = { frames: 0, hist: new Array(bins).fill(0) };
    };
    afterEach(() => {
        delete (globalThis as { __labFrameCounter?: Counter }).__labFrameCounter;
    });

    it("counts nothing, and does not appear, unless the lab installed it", () => {
        for (const id of ["a", "b"]) requestStreamFlush(id, () => {});
        frame();
        expect((globalThis as { __labFrameCounter?: Counter }).__labFrameCounter).toBeUndefined();
    });

    it("counts the panes each frame flushed: all pending ones with no input, one while interacting", () => {
        install();
        for (const id of ["a", "b", "c"]) requestStreamFlush(id, () => {});
        frame(); // no input: three panes in one frame
        clock += INTERACTING_MIN_GAP_MS;
        for (const id of ["a", "b"]) requestStreamFlush(id, () => {});
        __markInputForTests();
        frame(); // interacting: one pane
        clock += 16;
        frame(); // the other
        expect(counter().frames).toBe(3);
        expect(counter().hist).toEqual([0, 2, 0, 1, 0]);
    });

    it("puts a frame with more panes than the histogram has slots in the last slot", () => {
        install(4);
        for (const id of ["a", "b", "c", "d", "e", "f"]) requestStreamFlush(id, () => {});
        frame();
        expect(counter().hist).toEqual([0, 0, 0, 1]);
    });

    it("counts a pane whose flush throws, and ignores a frame in which nothing flushed", () => {
        install();
        // The scheduler reports a pane's error on a microtask; catch it here so it isn't an unhandled error.
        const errors: unknown[] = [];
        const qm = vi.spyOn(globalThis, "queueMicrotask").mockImplementation((cb) => {
            try {
                cb();
            } catch (e) {
                errors.push(e);
            }
        });
        requestStreamFlush("a", () => {
            throw new Error("boom");
        });
        expect(() => frame()).not.toThrow();
        expect(errors).toHaveLength(1);
        qm.mockRestore();
        expect(counter().hist[1]).toBe(1);
        requestStreamFlush("b", () => {});
        cancelStreamFlush("b"); // nothing pending and the frame is not armed
        frame();
        expect(counter().frames).toBe(1);
    });

    it("a lab that took the counter away stops it: a null counter counts nothing", () => {
        (globalThis as { __labFrameCounter?: Counter | null }).__labFrameCounter = null;
        requestStreamFlush("a", () => {});
        expect(() => frame()).not.toThrow();
    });
});

describe("stream scheduler", () => {
    it("without user input, every pending pane flushes in the next frame (the old behaviour)", () => {
        const order: string[] = [];
        for (const id of ["a", "b", "c"]) requestStreamFlush(id, () => order.push(id));
        expect(order).toEqual([]);
        frame();
        expect(order).toEqual(["a", "b", "c"]);
        expect(frames).toHaveLength(0);
    });

    it("while the user is interacting, one pane flushes per frame, oldest request first", () => {
        const order: string[] = [];
        for (const id of ["a", "b", "c"]) requestStreamFlush(id, () => order.push(id));
        __markInputForTests();
        frame();
        expect(order).toEqual(["a"]);
        clock += 16;
        frame();
        expect(order).toEqual(["a", "b"]);
        clock += 16;
        frame();
        expect(order).toEqual(["a", "b", "c"]);
        expect(frames).toHaveLength(0);
    });

    it("a pane that flushed and asks again goes to the back of the queue (round-robin)", () => {
        const order: string[] = [];
        const req = (id: string) => requestStreamFlush(id, () => order.push(id));
        req("a");
        req("b");
        __markInputForTests();
        frame(); // a
        req("a"); // a streams more
        clock += 16;
        frame(); // b first: it has waited longer
        clock += 16;
        frame(); // then a
        expect(order).toEqual(["a", "b", "a"]);
    });

    it("once the oldest has waited STARVATION_MS, two panes flush per frame — never more", () => {
        const order: string[] = [];
        for (const id of ["a", "b", "c", "d"]) requestStreamFlush(id, () => order.push(id));
        __markInputForTests();
        frame(); // a
        clock += STARVATION_MS; // b, c, d have all now waited the full window
        __markInputForTests();
        frame();
        expect(order).toEqual(["a", "b", "c"]); // two, oldest first, not all three
        clock += 16;
        frame();
        expect(order).toEqual(["a", "b", "c", "d"]);
    });

    it(`sustained typing with 8 panes streaming: at most ${MAX_PANES_PER_FRAME_WHILE_INTERACTING} per frame, every pane served within the starvation delay + ceil(8/2) frames`, () => {
        const panes = ["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7"];
        const lastServed = new Map<string, number>();
        let frameNo = 0;
        const request = (id: string) =>
            requestStreamFlush(id, () => {
                perFrame++;
                lastServed.set(id, frameNo);
                request(id); // every pane is streaming continuously
            });
        let perFrame = 0;
        for (const id of panes) request(id);
        let maxPerFrame = 0;
        let maxGap = 0;
        const prev = new Map<string, number>();
        for (frameNo = 1; frameNo <= 200; frameNo++) {
            __markInputForTests(); // the user never stops typing
            perFrame = 0;
            frame();
            maxPerFrame = Math.max(maxPerFrame, perFrame);
            for (const [id, f] of lastServed) {
                if (f === frameNo && prev.has(id)) maxGap = Math.max(maxGap, f - prev.get(id)!);
                if (f === frameNo) prev.set(id, f);
            }
            clock += 33; // ~30 fps under load
        }
        expect(maxPerFrame).toBeLessThanOrEqual(MAX_PANES_PER_FRAME_WHILE_INTERACTING);
        // The budget rises to 2 only once the oldest has waited STARVATION_MS
        // (ceil(100 / 33) = 4 frames here), then the queue drains 2 a frame.
        const frameMs = 33;
        expect(maxGap).toBeLessThanOrEqual(Math.ceil(STARVATION_MS / frameMs) + Math.ceil(panes.length / 2));
        expect(new Set(lastServed.keys()).size).toBe(panes.length);
    });

    it("interaction mode ends INPUT_WINDOW_MS after the last input", () => {
        const order: string[] = [];
        for (const id of ["a", "b", "c"]) requestStreamFlush(id, () => order.push(id));
        __markInputForTests();
        clock += INPUT_WINDOW_MS; // input is now stale
        frame();
        expect(order).toEqual(["a", "b", "c"]);
    });

    it("requests are idempotent per pane: keep their place and time, run the newest flush once", () => {
        const calls: string[] = [];
        requestStreamFlush("a", () => calls.push("a1"));
        requestStreamFlush("b", () => calls.push("b"));
        clock += 50;
        requestStreamFlush("a", () => calls.push("a2")); // still first in line
        __markInputForTests();
        frame();
        expect(calls).toEqual(["a2"]);
        expect(hasPendingStreamFlush("b")).toBe(true);
        expect(frames).toHaveLength(1); // exactly one frame armed
    });

    it("cancel withdraws a request; with nothing left, the frame is not armed", () => {
        const calls: string[] = [];
        requestStreamFlush("a", () => calls.push("a"));
        cancelStreamFlush("a");
        expect(hasPendingStreamFlush("a")).toBe(false);
        expect(frames).toHaveLength(0);
        frame();
        expect(calls).toEqual([]);
    });

    it("one pane's exception does not stop the others, and is still reported", async () => {
        const calls: string[] = [];
        const errors: unknown[] = [];
        const qm = vi.spyOn(globalThis, "queueMicrotask").mockImplementation((cb) => {
            try {
                cb();
            } catch (e) {
                errors.push(e);
            }
        });
        requestStreamFlush("a", () => {
            throw new Error("boom");
        });
        requestStreamFlush("b", () => calls.push("b"));
        frame();
        expect(calls).toEqual(["b"]);
        expect(errors).toHaveLength(1);
        expect((errors[0] as Error).message).toBe("boom");
        qm.mockRestore();
    });

    it("a real key event anywhere in the page counts as interaction", () => {
        const order: string[] = [];
        for (const id of ["a", "b"]) requestStreamFlush(id, () => order.push(id));
        document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "x", bubbles: true }));
        frame();
        expect(order).toEqual(["a"]);
    });
});

describe("slow flushes in the log", () => {
    it("names the block of a flush that took SLOW_FLUSH_MS or more, and nothing else about it", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        requestStreamFlush("0123456789abcdef#1", () => {
            clock += SLOW_FLUSH_MS + 40;
        });
        requestStreamFlush("fedcba9876543210#1", () => {
            clock += SLOW_FLUSH_MS - 1;
        });
        frame();
        expect(warn).toHaveBeenCalledTimes(1);
        expect(warn).toHaveBeenCalledWith("[perf] slow-flush block=01234567 56ms");
        warn.mockRestore();
    });

    it("writes at most 12 lines a minute and counts the rest into the next line", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        for (let i = 0; i < 15; i++) {
            requestStreamFlush(`b${i}#1`, () => {
                clock += SLOW_FLUSH_MS + 1;
            });
            frame();
        }
        expect(warn).toHaveBeenCalledTimes(12);
        clock += 61_000;
        requestStreamFlush("late#1", () => {
            clock += SLOW_FLUSH_MS + 1;
        });
        frame();
        expect(warn).toHaveBeenCalledTimes(13);
        expect(warn.mock.calls[12][0]).toMatch(/\(\+3 slow flushes not logged\)$/);
        warn.mockRestore();
    });
});

describe("a frame's own limits", () => {
    it(`flushes at most ${MAX_PANES_PER_FRAME_IDLE} panes in a frame even when nobody is typing, the rest the frame after`, () => {
        const order: string[] = [];
        for (const id of ["a", "b", "c", "d", "e"]) requestStreamFlush(id, () => order.push(id));
        frame();
        expect(order).toEqual(["a", "b", "c"]);
        clock += 16;
        frame();
        expect(order).toEqual(["a", "b", "c", "d", "e"]);
    });

    it("stops adding panes once the frame's flushes took the budget, but always runs one", () => {
        const order: string[] = [];
        const slow = (id: string) => () => {
            order.push(id);
            clock += FRAME_BUDGET_MS + 2; // a flush that blew the budget by itself
        };
        for (const id of ["a", "b", "c"]) requestStreamFlush(id, slow(id));
        frame();
        expect(order).toEqual(["a"]);
        clock += 16;
        frame();
        expect(order).toEqual(["a", "b"]);
        clock += 16;
        frame();
        expect(order).toEqual(["a", "b", "c"]);
    });

    it("does not count a pane's own delay against the frame: two quick flushes share a frame", () => {
        const order: string[] = [];
        for (const id of ["a", "b"]) requestStreamFlush(id, () => order.push(id));
        frame();
        expect(order).toEqual(["a", "b"]);
    });
});

describe("flush rates", () => {
    beforeEach(() => {
        // Only the timers: the frame callback and the clock stay the manual ones set up above.
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    });
    afterEach(() => {
        vi.useRealTimers();
        Object.defineProperty(document, "hidden", { value: false, configurable: true });
    });
    /** Move the manual clock and let a timer-armed wake-up fire, then run the frame it asks for. */
    const advance = (ms: number): void => {
        clock += ms;
        vi.advanceTimersByTime(ms);
        frame();
    };

    it("a background pane is not due until BACKGROUND_DELAY_MS after its request", () => {
        const order: string[] = [];
        requestStreamFlush("bg", () => order.push("bg"), () => "background");
        frame();
        expect(order).toEqual([]);
        advance(BACKGROUND_DELAY_MS);
        expect(order).toEqual(["bg"]);
    });

    it("a hidden pane waits HIDDEN_DELAY_MS, and the visible panes go first", () => {
        const order: string[] = [];
        requestStreamFlush("hid", () => order.push("hid"), () => "hidden");
        requestStreamFlush("bg", () => order.push("bg"), () => "background");
        requestStreamFlush("full", () => order.push("full"));
        frame(); // only the full pane is due
        expect(order).toEqual(["full"]);
        advance(BACKGROUND_DELAY_MS);
        expect(order).toEqual(["full", "bg"]);
        advance(HIDDEN_DELAY_MS);
        expect(order).toEqual(["full", "bg", "hid"]);
    });

    it("at most one hidden pane flushes in a frame", () => {
        const order: string[] = [];
        for (const id of ["h1", "h2", "h3"]) requestStreamFlush(id, () => order.push(id), () => "hidden");
        advance(HIDDEN_DELAY_MS);
        expect(order).toEqual(["h1"]);
        clock += 16;
        frame();
        expect(order).toEqual(["h1", "h2"]);
        clock += 16;
        frame();
        expect(order).toEqual(["h1", "h2", "h3"]);
    });

    it("reads the rate at each frame, so a pane that is shown flushes at once", () => {
        const order: string[] = [];
        let rate: FlushRate = "hidden";
        requestStreamFlush("p", () => order.push("p"), () => rate);
        advance(10);
        expect(order).toEqual([]);
        rate = "full";
        requestStreamFlush("p", () => order.push("p"), () => rate); // asks again: the wake-up is recomputed
        frame();
        expect(order).toEqual(["p"]);
    });

    it("a request that has waited MAX_WAIT_MS goes before the full panes", () => {
        const order: string[] = [];
        requestStreamFlush("old", () => order.push("old"), () => "background");
        clock += MAX_WAIT_MS;
        for (const id of ["f1", "f2", "f3"]) requestStreamFlush(id, () => order.push(id));
        vi.advanceTimersByTime(MAX_WAIT_MS);
        frame();
        expect(order).toEqual(["old", "f1", "f2"]); // the cap of three, with the starved one first
    });

    it("a page that draws no frames flushes the oldest pane every HIDDEN_DRAIN_MS", () => {
        Object.defineProperty(document, "hidden", { value: true, configurable: true });
        const order: string[] = [];
        for (const id of ["a", "b"]) requestStreamFlush(id, () => order.push(id));
        vi.advanceTimersByTime(HIDDEN_DRAIN_MS - 1);
        expect(order).toEqual([]);
        vi.advanceTimersByTime(1);
        expect(order).toEqual(["a"]);
        vi.advanceTimersByTime(HIDDEN_DRAIN_MS);
        expect(order).toEqual(["a", "b"]);
        expect(streamSchedulerStats().drained).toBe(2);
    });

    it("a background request is not left behind the later wake-up a hidden pane had set", () => {
        const order: string[] = [];
        requestStreamFlush("hid", () => order.push("hid"), () => "hidden");
        requestStreamFlush("bg", () => order.push("bg"), () => "background");
        advance(BACKGROUND_DELAY_MS);
        expect(order).toEqual(["bg"]);
    });

    it("drains a page that was hidden after its frame was already requested", () => {
        const order: string[] = [];
        requestStreamFlush("a", () => order.push("a")); // a frame is now pending and will never fire
        Object.defineProperty(document, "hidden", { value: true, configurable: true });
        requestStreamFlush("b", () => order.push("b"));
        vi.advanceTimersByTime(HIDDEN_DRAIN_MS);
        expect(order).toEqual(["a"]);
    });

    it("drains when the page is hidden after its frame was requested, with no further request", () => {
        const order: string[] = [];
        requestStreamFlush("a", () => order.push("a")); // a frame is now pending and will never fire
        Object.defineProperty(document, "hidden", { value: true, configurable: true });
        document.dispatchEvent(new Event("visibilitychange"));
        vi.advanceTimersByTime(HIDDEN_DRAIN_MS - 1);
        expect(order).toEqual([]);
        vi.advanceTimersByTime(1);
        expect(order).toEqual(["a"]);
        expect(streamSchedulerStats().drained).toBe(1);
    });

    it("stops draining when the page is shown again, and the next frame flushes", () => {
        const order: string[] = [];
        requestStreamFlush("a", () => order.push("a"));
        Object.defineProperty(document, "hidden", { value: true, configurable: true });
        document.dispatchEvent(new Event("visibilitychange"));
        vi.advanceTimersByTime(HIDDEN_DRAIN_MS - 1);
        Object.defineProperty(document, "hidden", { value: false, configurable: true });
        document.dispatchEvent(new Event("visibilitychange"));
        vi.advanceTimersByTime(HIDDEN_DRAIN_MS * 2);
        expect(order).toEqual([]);
        expect(streamSchedulerStats().drained).toBe(0);
        frame();
        expect(order).toEqual(["a"]);
    });

    it("counts what it did", () => {
        for (const id of ["a", "b", "c", "d"]) requestStreamFlush(id, () => {});
        frame();
        const s = streamSchedulerStats();
        expect(s.frames).toBe(1);
        expect(s.panes).toBe(MAX_PANES_PER_FRAME_IDLE);
        expect(s.maxPanesInFrame).toBe(MAX_PANES_PER_FRAME_IDLE);
        expect(s.deferred).toBe(1);
    });
});

describe("frames that overlap a keystroke", () => {
    /** One pane that asks for a flush again each time it has flushed, as a streaming pane does, over `ms` of 16 ms frames. */
    function streamFor(ms: number, typing: boolean): number {
        let flushes = 0;
        const ask = () => requestStreamFlush("p", () => { flushes++; ask(); });
        ask();
        for (let at = 0; at < ms; at += 16) {
            if (typing) __markInputForTests();
            frame();
            clock += 16;
        }
        return flushes;
    }

    it("a streaming pane flushes every frame with nobody typing, and every other frame while typing", () => {
        const idle = streamFor(960, false);
        __resetStreamSchedulerForTests();
        frames = [];
        const typing = streamFor(960, true);
        expect(idle).toBe(60);
        expect(typing).toBeLessThanOrEqual(31);
        expect(typing).toBeGreaterThanOrEqual(28);
    });

    it("the tokens that waited go out in the next flush: the pane is flushed again after the gap, never dropped", () => {
        const order: number[] = [];
        requestStreamFlush("p", () => order.push(clock));
        __markInputForTests();
        frame();
        requestStreamFlush("p", () => order.push(clock));
        clock += 16;
        __markInputForTests();
        frame();
        expect(order).toHaveLength(1);
        clock += 16;
        __markInputForTests();
        frame();
        expect(order).toHaveLength(2);
        expect(hasPendingStreamFlush("p")).toBe(false);
    });

    it("a pane that waits for the gap is woken by a frame, and the gap does not apply once typing has stopped", () => {
        requestStreamFlush("p", () => {});
        __markInputForTests();
        frame();
        const again = vi.fn();
        requestStreamFlush("p", again);
        clock += INPUT_WINDOW_MS;
        frame();
        expect(again).toHaveBeenCalledTimes(1);
    });

    describe("input the browser is holding", () => {
        let pendingInput = false;
        beforeEach(() => {
            pendingInput = false;
            vi.stubGlobal("navigator", { scheduling: { isInputPending: () => pendingInput } });
        });

        it("leaves the frame's flushes to the next one, and says so", () => {
            const flush = vi.fn();
            requestStreamFlush("p", flush);
            pendingInput = true;
            frame();
            expect(flush).not.toHaveBeenCalled();
            expect(streamSchedulerStats().yielded).toBe(1);
            expect(frames).toHaveLength(1);
            pendingInput = false;
            clock += 16;
            frame();
            expect(flush).toHaveBeenCalledTimes(1);
        });

        it("does not hold a pane back once it has waited STARVATION_MS, however much input comes", () => {
            const flush = vi.fn();
            requestStreamFlush("p", flush);
            pendingInput = true;
            clock += STARVATION_MS;
            frame();
            expect(flush).toHaveBeenCalledTimes(1);
        });

        it("stops after the pane it is on when input arrives between panes", () => {
            const order: string[] = [];
            requestStreamFlush("a", () => {
                order.push("a");
                pendingInput = true;
            });
            requestStreamFlush("b", () => order.push("b"));
            frame();
            expect(order).toEqual(["a"]);
            pendingInput = false;
            clock += 16;
            frame();
            expect(order).toEqual(["a", "b"]);
        });

        it("asks nothing of a browser that has no way to say", () => {
            vi.stubGlobal("navigator", {});
            const flush = vi.fn();
            requestStreamFlush("p", flush);
            frame();
            expect(flush).toHaveBeenCalledTimes(1);
            expect(streamSchedulerStats().yielded).toBe(0);
        });
    });
});

describe("while a border is dragged", () => {
    const [dragging, setDragging] = createSignal(false);
    let stopSource: () => void;
    beforeEach(() => {
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
        stopSource = gestureSource("splitter", dragging);
        setDragging(true);
    });
    afterEach(() => {
        setDragging(false);
        stopSource();
        vi.useRealTimers();
    });

    it("a streaming pane waits the slow delay, not one frame, so the drag's frames are left to the border", () => {
        let flushed = 0;
        requestStreamFlush("a", () => flushed++, () => "full");
        frame();
        expect(flushed).toBe(0);
        clock += HIDDEN_DELAY_MS;
        vi.advanceTimersByTime(HIDDEN_DELAY_MS);
        frame();
        expect(flushed).toBe(1);
    });

    it("flushes at most one pane a frame, whatever rate each asks for, and drops none", () => {
        const order: string[] = [];
        requestStreamFlush("a", () => order.push("a"));
        requestStreamFlush("b", () => order.push("b"), () => "background");
        clock += HIDDEN_DELAY_MS;
        vi.advanceTimersByTime(HIDDEN_DELAY_MS);
        frame();
        expect(order).toEqual(["a"]);
        frame();
        expect(order).toEqual(["a", "b"]);
    });

    it("goes back to a frame once the border is let go", () => {
        setDragging(false);
        let flushed = 0;
        requestStreamFlush("a", () => flushed++, () => "full");
        frame();
        expect(flushed).toBe(1);
    });
});

describe("a hidden pane while the person types", () => {
    beforeEach(() => {
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    });
    afterEach(() => {
        vi.useRealTimers();
    });
    const pass = (ms: number) => {
        clock += ms;
        vi.advanceTimersByTime(ms);
        frame();
    };

    it("does not flush until they pause, while the typed pane keeps flushing", () => {
        const order: string[] = [];
        __markInputForTests();
        requestStreamFlush("hid", () => order.push("hid"), () => "hidden");
        requestStreamFlush("full", () => order.push("full"));
        pass(HIDDEN_DELAY_MS);
        expect(order).toEqual(["full"]);
        pass(TYPING_PAUSE_MS - HIDDEN_DELAY_MS - 1);
        expect(order).toEqual(["full"]);
        pass(1);
        frame();
        expect(order).toEqual(["full", "hid"]);
    });

    it("flushes once it has waited MAX_HOLD_MS, though the typing never pauses", () => {
        const flush = vi.fn();
        __markInputForTests();
        requestStreamFlush("hid", flush, () => "hidden");
        for (let at = 100; at < MAX_HOLD_MS; at += 100) {
            pass(100);
            __markInputForTests();
        }
        expect(flush).not.toHaveBeenCalled();
        pass(100);
        frame();
        expect(flush).toHaveBeenCalledTimes(1);
    });
});
