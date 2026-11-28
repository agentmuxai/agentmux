// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
    BACKGROUND_DELAY_MS,
    FRAME_BUDGET_MS,
    HIDDEN_DELAY_MS,
    HIDDEN_DRAIN_MS,
    INPUT_WINDOW_MS,
    MAX_PANES_PER_FRAME_IDLE,
    MAX_PANES_PER_FRAME_WHILE_INTERACTING,
    MAX_WAIT_MS,
    SLICE_BUDGET_IDLE_MS,
    SLICE_BUDGET_INTERACTING_MS,
    SLOW_FLUSH_MS,
    STARVATION_MS,
    type FlushRate,
    __markInputForTests,
    __resetStreamSchedulerForTests,
    cancelStreamFlush,
    hasPendingStreamFlush,
    noteFlushDetail,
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
    __resetStreamSchedulerForTests();
});
afterEach(() => {
    __resetStreamSchedulerForTests();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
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

    it("a page that draws no frames runs a few slices of the backlog it is draining each tick, not one a second", () => {
        Object.defineProperty(document, "hidden", { value: true, configurable: true });
        let left = 10;
        let calls = 0;
        requestStreamFlush("a", () => {
            calls++;
            clock += 5;
            return --left > 0;
        });
        vi.advanceTimersByTime(HIDDEN_DRAIN_MS);
        expect(calls).toBeGreaterThan(1);
        expect(calls).toBeLessThanOrEqual(4);
        vi.advanceTimersByTime(HIDDEN_DRAIN_MS);
        expect(calls).toBeGreaterThan(4);
    });

    it("the next slice of a backlog is due at once, even for a hidden pane: its delay was waited before the first slice", () => {
        let left = 3;
        let calls = 0;
        requestStreamFlush("h", () => {
            calls++;
            return --left > 0;
        }, () => "hidden");
        advance(HIDDEN_DELAY_MS);
        expect(calls).toBe(1);
        advance(16); // well under HIDDEN_DELAY_MS
        expect(calls).toBe(2);
        advance(16);
        expect(calls).toBe(3);
    });

    it("a flush that requests itself again and returns true still has its next slice counted, and due at once", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        let left = 3;
        const flush = (): boolean => {
            clock += SLOW_FLUSH_MS + 4;
            left--;
            if (left > 0) requestStreamFlush("0123456789abcdef#1", flush, () => "hidden");
            return left > 0;
        };
        requestStreamFlush("0123456789abcdef#1", flush, () => "hidden");
        advance(HIDDEN_DELAY_MS);
        advance(16);
        advance(16);
        expect(left).toBe(0); // three slices in 32 ms, not 250 ms apart
        expect(warn.mock.calls.map((c) => c[0])).toEqual([
            "[perf] slow-flush block=01234567 20ms slice=1 more=1",
            "[perf] slow-flush block=01234567 20ms slice=2 more=1",
            "[perf] slow-flush block=01234567 20ms slice=3",
        ]);
        warn.mockRestore();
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

describe("a flush that has more to do (a sliced flush)", () => {
    it("is given a slice: it yields once the budget is used, and asks for the next frame", () => {
        const slices: number[] = [];
        let left = 40;
        requestStreamFlush("a", (shouldYield) => {
            let done = 0;
            while (left > 0) {
                left--;
                done++;
                clock += 2; // each item takes 2 ms
                if (shouldYield?.()) break;
            }
            slices.push(done);
            return left > 0;
        });
        frame();
        const per = SLICE_BUDGET_IDLE_MS / 2;
        expect(slices).toEqual([per]);
        expect(hasPendingStreamFlush("a")).toBe(true);
        for (let i = 0; i < 4; i++) {
            clock += 16;
            frame();
        }
        expect(slices).toEqual([per, per, per, 40 - 3 * per]); // every item ran, one slice a frame
        expect(hasPendingStreamFlush("a")).toBe(false);
    });

    it("uses the smaller slice while the user is typing", () => {
        let done = 0;
        requestStreamFlush("a", (shouldYield) => {
            done = 0;
            while (done < 100) {
                done++;
                clock += 1;
                if (shouldYield?.()) break;
            }
            return done < 100;
        });
        __markInputForTests();
        frame();
        expect(done).toBe(SLICE_BUDGET_INTERACTING_MS);
    });

    it("goes to the back of the queue, so the panes that were waiting run between its slices", () => {
        const order: string[] = [];
        let left = 3;
        requestStreamFlush("big", () => {
            order.push("big");
            return --left > 0;
        });
        requestStreamFlush("b", () => void order.push("b"));
        requestStreamFlush("c", () => void order.push("c"));
        __markInputForTests();
        for (let i = 0; i < 6; i++) {
            clock += 16;
            frame();
        }
        expect(order).toEqual(["big", "b", "c", "big", "big"]);
        expect(hasPendingStreamFlush("big")).toBe(false);
    });

    it("lets a flush that returns nothing, true or false behave as before, and counts the sliced ones", () => {
        requestStreamFlush("a", () => undefined);
        requestStreamFlush("b", () => false);
        let left = 2;
        requestStreamFlush("c", () => --left > 0);
        frame();
        expect(streamSchedulerStats().sliced).toBe(1);
        expect(hasPendingStreamFlush("a")).toBe(false);
        expect(hasPendingStreamFlush("b")).toBe(false);
        expect(hasPendingStreamFlush("c")).toBe(true);
    });

    it("keeps the request the flush itself made, not a second one", () => {
        let calls = 0;
        const flush = (): boolean => {
            calls++;
            if (calls === 1) requestStreamFlush("a", flush); // more arrived while it ran
            return true;
        };
        requestStreamFlush("a", flush);
        frame();
        clock += 16;
        frame();
        expect(calls).toBe(2); // one request per frame, never two
    });

    it("says in the slow-flush line that it has more, with the counts the flush noted", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        requestStreamFlush("0123456789abcdef#1", () => {
            noteFlushDetail("msgs=40 kept=900");
            clock += SLOW_FLUSH_MS + 4;
            return true;
        });
        frame();
        expect(warn).toHaveBeenCalledWith("[perf] slow-flush block=01234567 20ms slice=1 more=1 msgs=40 kept=900");
        warn.mockRestore();
    });

    it("a flush's detail is not carried to the next flush", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        requestStreamFlush("aaaaaaaa#1", () => noteFlushDetail("msgs=1"));
        requestStreamFlush("bbbbbbbb#1", () => {
            clock += SLOW_FLUSH_MS + 1;
        });
        frame();
        expect(warn).toHaveBeenCalledWith("[perf] slow-flush block=bbbbbbbb 17ms");
        warn.mockRestore();
    });
});

describe("slow-flush slice numbers", () => {
    it("numbers the slices of one backlog, so the last one says how many it took", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        let left = 3;
        requestStreamFlush("0123456789abcdef#1", () => {
            clock += SLOW_FLUSH_MS + 4;
            return --left > 0;
        });
        for (let i = 0; i < 3; i++) {
            clock += 16;
            frame();
        }
        expect(warn.mock.calls.map((c) => c[0])).toEqual([
            "[perf] slow-flush block=01234567 20ms slice=1 more=1",
            "[perf] slow-flush block=01234567 20ms slice=2 more=1",
            "[perf] slow-flush block=01234567 20ms slice=3",
        ]);
        warn.mockRestore();
    });
});

describe("slice bookkeeping when a flush asks again itself", () => {
    it("what several parts of one flush note is joined into the one line", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        requestStreamFlush("0123456789abcdef#1", () => {
            noteFlushDetail("nodes=3 chunks=9");
            noteFlushDetail("msgs=40 kept=0");
            clock += SLOW_FLUSH_MS + 1;
        });
        frame();
        expect(warn).toHaveBeenCalledWith("[perf] slow-flush block=01234567 17ms nodes=3 chunks=9 msgs=40 kept=0");
        warn.mockRestore();
    });

    it("a request marked as a continuation is due at once, whatever its rate", () => {
        let calls = 0;
        requestStreamFlush("h", () => void calls++, () => "hidden", true);
        frame();
        expect(calls).toBe(1);
    });
});
