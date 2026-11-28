// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StreamFlushQueue } from "./stream-flush-queue";
import { createPaneInbox, createStreamInbox, withInboxFirst } from "./stream-inbox";
import {
    HIDDEN_DELAY_MS,
    MAX_PANES_PER_FRAME_IDLE,
    SLICE_BUDGET_IDLE_MS,
    __resetStreamSchedulerForTests,
    hasPendingStreamFlushForBlock,
    type FlushRate,
} from "./stream-scheduler";

// Manual frames and a controllable clock, as in stream-scheduler.test.ts.
let frames: FrameRequestCallback[] = [];
let clock = 1000;
function frame(advance = 16): void {
    clock += advance;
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
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    __resetStreamSchedulerForTests();
});
afterEach(() => {
    __resetStreamSchedulerForTests();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

/** Move the clock and let a timer-armed wake-up fire, then run the frame it asks for. */
function advance(ms: number): void {
    clock += ms;
    vi.advanceTimersByTime(ms);
    frame(0);
}

describe("a pane's stream inbox", () => {
    it("keeps a burst of messages and hands all of them on, in order, in one turn of the next frame", () => {
        const got: number[] = [];
        const after = vi.fn();
        const inbox = createStreamInbox<number>("blk", (n) => got.push(n), undefined, after);
        for (let i = 0; i < 40; i++) inbox.push(i);

        expect(got).toEqual([]);
        expect(inbox.size()).toBe(40);
        expect(frames).toHaveLength(1); // one request for the whole burst, not one per message

        frame();
        expect(got).toEqual(Array.from({ length: 40 }, (_, i) => i));
        expect(after).toHaveBeenCalledTimes(1);
        expect(inbox.size()).toBe(0);
    });

    it("hands the next frame's messages on in a second turn", () => {
        const turns: number[][] = [];
        let current: number[] = [];
        const inbox = createStreamInbox<number>("blk", (n) => current.push(n), undefined, () => {
            turns.push(current);
            current = [];
        });
        inbox.push(1);
        inbox.push(2);
        frame();
        inbox.push(3);
        frame();
        expect(turns).toEqual([[1, 2], [3]]);
    });

    it("is one scheduler slot per pane: more panes than a frame's cap spread over frames, none dropped", () => {
        const panes = MAX_PANES_PER_FRAME_IDLE + 2;
        const handed: string[] = [];
        const inboxes = Array.from({ length: panes }, (_, p) => createStreamInbox<number>(`b${p}`, (n) => handed.push(`b${p}:${n}`)));
        inboxes.forEach((inbox) => {
            inbox.push(1);
            inbox.push(2);
        });

        frame();
        expect(handed).toHaveLength(MAX_PANES_PER_FRAME_IDLE * 2);
        frame();
        expect(handed).toHaveLength(panes * 2);
        expect(new Set(handed).size).toBe(panes * 2);
    });

    it("keeps a hidden pane's messages until its slow turn, then hands every one on at once", () => {
        let rate: FlushRate = "hidden";
        const got: number[] = [];
        const inbox = createStreamInbox<number>("blk", (n) => got.push(n), () => rate);
        for (let i = 0; i < 25; i++) inbox.push(i);

        frame();
        expect(got).toEqual([]); // not due: a hidden pane waits
        advance(HIDDEN_DELAY_MS);
        expect(got).toHaveLength(25);
        expect(got).toEqual([...got].sort((a, b) => a - b));
        rate = "full";
        inbox.push(99);
        frame();
        expect(got.at(-1)).toBe(99);
    });

    it("a pane shown again is handed on at its new rate as soon as the scheduler is asked again", () => {
        let rate: FlushRate = "hidden";
        const got: number[] = [];
        const inbox = createStreamInbox<number>("blk", (n) => got.push(n), () => rate);
        inbox.push(1);
        frame();
        expect(got).toEqual([]);
        rate = "full";
        inbox.push(2); // the next request re-arms the scheduler, which reads the rate afresh
        advance(16);
        expect(got).toEqual([1, 2]);
    });

    it("counts as the block's pending work until it has been handed on", () => {
        const inbox = createStreamInbox<number>("blk", () => {});
        inbox.push(1);
        expect(hasPendingStreamFlushForBlock("blk")).toBe(true);
        frame();
        expect(hasPendingStreamFlushForBlock("blk")).toBe(false);
    });

    it("flushNow hands on at once, in order, and leaves no turn requested", () => {
        const got: number[] = [];
        const inbox = createStreamInbox<number>("blk", (n) => got.push(n));
        inbox.push(1);
        inbox.push(2);
        inbox.flushNow();
        expect(got).toEqual([1, 2]);
        expect(hasPendingStreamFlushForBlock("blk")).toBe(false);
        frame();
        expect(got).toEqual([1, 2]);
    });

    it("a message that throws is reported and the ones after it still go on", () => {
        const got: number[] = [];
        const reported: (() => void)[] = [];
        vi.stubGlobal("queueMicrotask", (fn: () => void) => reported.push(fn));
        const inbox = createStreamInbox<number>("blk", (n) => {
            if (n === 2) throw new Error("bad message");
            got.push(n);
        });
        [1, 2, 3].forEach((n) => inbox.push(n));
        frame();
        expect(got).toEqual([1, 3]);
        expect(reported).toHaveLength(1);
        expect(reported[0]).toThrow("bad message");
    });

    it("drops what it keeps when the pane goes away, and takes no more", () => {
        const got: number[] = [];
        const inbox = createStreamInbox<number>("blk", (n) => got.push(n));
        inbox.push(1);
        inbox.dispose();
        inbox.push(2);
        frame();
        expect(got).toEqual([]);
        expect(inbox.size()).toBe(0);
        expect(hasPendingStreamFlushForBlock("blk")).toBe(false);
    });
});

describe("createPaneInbox", () => {
    const makeSubject = () => {
        const listeners: ((msg: number) => void)[] = [];
        return {
            listeners,
            subject: {
                subscribe: (fn: (msg: number) => void) => {
                    listeners.push(fn);
                    return { unsubscribe: () => void listeners.splice(listeners.indexOf(fn), 1) };
                },
            },
            emit: (msg: number) => [...listeners].forEach((fn) => fn(msg)),
        };
    };
    const fakeRaw = (calls: string[]) =>
        ({
            pushNewNode: () => calls.push("node"),
            pushToolChunk: () => calls.push("chunk"),
            flushNow: () => calls.push("write"),
        }) as unknown as StreamFlushQueue;

    it("keeps what the subject sends until the pane's frame, then delivers it in order and writes once", () => {
        const calls: string[] = [];
        const pane = createPaneInbox<number>("blk", fakeRaw(calls), () => false);
        const { subject, emit } = makeSubject();
        const got: number[] = [];
        pane.subscribe(subject, (n) => got.push(n));
        [1, 2, 3].forEach(emit);
        expect(got).toEqual([]);
        frame();
        expect(got).toEqual([1, 2, 3]);
        expect(calls).toEqual(["write"]);
    });

    it("a tool chunk is queued behind what the pane holds, and the delivery's nodes are written in the same turn", () => {
        const calls: string[] = [];
        const pane = createPaneInbox<number>("blk", fakeRaw(calls), () => false);
        const { subject, emit } = makeSubject();
        pane.subscribe(subject, (n) => calls.push(`msg${n}`));
        emit(1);
        pane.queue.pushToolChunk("t", {} as never);
        expect(calls).toEqual([]); // the chunk's arrival hands nothing on: it waits its turn
        frame();
        expect(calls).toEqual(["msg1", "chunk", "write"]);
    });

    it("a tool chunk with nothing held goes straight to the queue", () => {
        const calls: string[] = [];
        const pane = createPaneInbox<number>("blk", fakeRaw(calls), () => false);
        const { subject } = makeSubject();
        pane.subscribe(subject, (n) => calls.push(`msg${n}`));
        pane.queue.pushToolChunk("t", {} as never);
        expect(calls).toEqual(["chunk"]);
    });

    it("the teardown unsubscribes and drops what is kept", () => {
        const calls: string[] = [];
        const pane = createPaneInbox<number>("blk", fakeRaw(calls), () => false);
        const { subject, emit, listeners } = makeSubject();
        const got: number[] = [];
        const stop = pane.subscribe(subject, (n) => got.push(n));
        emit(1);
        stop();
        expect(listeners).toHaveLength(0);
        frame();
        expect(got).toEqual([]);
    });
});

describe("withInboxFirst", () => {
    const fakeQueue = (calls: string[]): StreamFlushQueue =>
        ({
            pushNewNode: () => calls.push("node"),
            pushToolChunk: () => calls.push("chunk"),
            pushShellCreate: () => calls.push("shell-create"),
            pushShellChunk: () => calls.push("shell-chunk"),
            pushShellExit: () => calls.push("shell-exit"),
        }) as unknown as StreamFlushQueue;

    it("asks the inbox to run a tool chunk or a shell's create, chunk or exit after what it keeps", () => {
        const calls: string[] = [];
        const wrapped = withInboxFirst(fakeQueue(calls), (run) => {
            calls.push("inbox");
            run();
        });
        wrapped.pushToolChunk("t", {} as never);
        wrapped.pushShellCreate({} as never);
        wrapped.pushShellChunk("s", {} as never);
        wrapped.pushShellExit("s", "exited" as never, 0, 0);
        expect(calls).toEqual(["inbox", "chunk", "inbox", "shell-create", "inbox", "shell-chunk", "inbox", "shell-exit"]);
    });

    it("leaves the other methods as they were", () => {
        const calls: string[] = [];
        const wrapped = withInboxFirst(fakeQueue(calls), (run) => {
            calls.push("inbox");
            run();
        });
        wrapped.pushNewNode({} as never);
        expect(calls).toEqual(["node"]);
    });
});

describe("a pane's stream inbox, sliced", () => {
    /** Each message costs 1 ms of the fake clock. */
    const costly = (got: number[]) => (n: number) => {
        got.push(n);
        clock += 1;
    };

    it("a big backlog is handed on over several frames, none dropped, the order kept, afterHandOn once per slice", () => {
        const got: number[] = [];
        const after = vi.fn();
        const inbox = createStreamInbox<number>("blk", costly(got), undefined, after);
        for (let i = 0; i < 100; i++) inbox.push(i);
        frame();
        expect(got.length).toBeGreaterThan(0);
        expect(got.length).toBeLessThan(100);
        expect(inbox.size()).toBe(100 - got.length);
        expect(after).toHaveBeenCalledTimes(1);
        let n = 0;
        while (frames.length > 0 && n++ < 50) frame();
        expect(got).toEqual(Array.from({ length: 100 }, (_, i) => i));
        expect(inbox.size()).toBe(0);
        expect(after.mock.calls.length).toBeGreaterThan(1);
    });

    it("a slice runs for its budget, not for the whole backlog", () => {
        const got: number[] = [];
        const inbox = createStreamInbox<number>("blk", costly(got));
        for (let i = 0; i < 500; i++) inbox.push(i);
        const before = clock + 16;
        frame();
        expect(clock - before).toBeLessThanOrEqual(SLICE_BUDGET_IDLE_MS + 1);
    });

    it("a message that arrives between slices is handed on after the ones that were waiting", () => {
        const got: number[] = [];
        const inbox = createStreamInbox<number>("blk", costly(got));
        for (let i = 0; i < 60; i++) inbox.push(i);
        frame();
        inbox.push(1000);
        let n = 0;
        while (frames.length > 0 && n++ < 50) frame();
        expect(got).toEqual([...Array.from({ length: 60 }, (_, i) => i), 1000]);
    });

    it("flushNow hands on everything kept, in one go, whatever it costs", () => {
        const got: number[] = [];
        const inbox = createStreamInbox<number>("blk", costly(got));
        for (let i = 0; i < 200; i++) inbox.push(i);
        inbox.flushNow();
        expect(got).toHaveLength(200);
        expect(inbox.size()).toBe(0);
        frame();
        expect(got).toHaveLength(200);
    });

    it("one message's failure does not stop the slice", async () => {
        const got: number[] = [];
        const inbox = createStreamInbox<number>("blk", (n) => {
            if (n === 1) throw new Error("bad message");
            got.push(n);
        });
        for (let i = 0; i < 4; i++) inbox.push(i);
        const errors: unknown[] = [];
        const onError = (e: unknown) => void errors.push(e);
        process.on("uncaughtException", onError);
        frame();
        await Promise.resolve();
        process.off("uncaughtException", onError);
        expect(got).toEqual([0, 2, 3]);
    });

    it("a delivery that reaches the inbox again (a tool chunk hands it on first) delivers nothing twice, and the tail stays in order", () => {
        const got: number[] = [];
        let inbox!: ReturnType<typeof createStreamInbox<number>>;
        inbox = createStreamInbox<number>("blk", (n) => {
            got.push(n);
            clock += 1;
            inbox.flushNow(); // withInboxFirst does this on a chunk or shell push, from inside a delivery
        });
        for (let i = 0; i < 100; i++) inbox.push(i);
        let n = 0;
        frame();
        while (frames.length > 0 && n++ < 50) frame();
        expect(got).toEqual(Array.from({ length: 100 }, (_, i) => i));
        expect(inbox.size()).toBe(0);
    });

    it("the same, handed on whole by flushNow", () => {
        const got: number[] = [];
        let inbox!: ReturnType<typeof createStreamInbox<number>>;
        inbox = createStreamInbox<number>("blk", (n) => {
            got.push(n);
            inbox.flushNow();
        });
        for (let i = 0; i < 10; i++) inbox.push(i);
        inbox.flushNow();
        expect(got).toEqual(Array.from({ length: 10 }, (_, i) => i));
    });

    it("a pane disposed in the middle of a slice hands on nothing more", () => {
        const got: number[] = [];
        let inbox!: ReturnType<typeof createStreamInbox<number>>;
        inbox = createStreamInbox<number>("blk", (n) => {
            got.push(n);
            if (n === 1) inbox.dispose();
        });
        for (let i = 0; i < 5; i++) inbox.push(i);
        frame();
        expect(got).toEqual([0, 1]);
        expect(inbox.size()).toBe(0);
        expect(frames).toHaveLength(0);
    });
});

describe("a pane's stream inbox, work queued behind its messages", () => {
    const costly = (got: (number | string)[]) => (n: number) => {
        got.push(n);
        clock += 1;
    };

    it("runs at once when nothing is kept", () => {
        const got: (number | string)[] = [];
        const inbox = createStreamInbox<number>("blk", costly(got));
        inbox.after(() => got.push("run"));
        expect(got).toEqual(["run"]);
    });

    it("waits for the messages kept before it, and does not force a backlog on in its own task", () => {
        const got: (number | string)[] = [];
        const inbox = createStreamInbox<number>("blk", costly(got));
        for (let i = 0; i < 100; i++) inbox.push(i);
        inbox.after(() => got.push("chunk"));
        expect(got).toEqual([]); // nothing handed on by the chunk's arrival
        let n = 0;
        while (frames.length > 0 && n++ < 50) frame();
        expect(got).toEqual([...Array.from({ length: 100 }, (_, i) => i), "chunk"]);
    });

    it("keeps its place between messages that arrive on either side of it", () => {
        const got: (number | string)[] = [];
        const inbox = createStreamInbox<number>("blk", costly(got));
        inbox.push(1);
        inbox.after(() => got.push("a"));
        inbox.push(2);
        inbox.after(() => got.push("b"));
        frame();
        expect(got).toEqual([1, "a", 2, "b"]);
    });

    it("work a delivery makes runs at once, in the order of the delivery (a record that makes a chunk)", () => {
        const got: (number | string)[] = [];
        let inbox!: ReturnType<typeof createStreamInbox<number>>;
        inbox = createStreamInbox<number>("blk", (n) => {
            got.push(n);
            inbox.after(() => got.push(`chunk-of-${n}`));
        });
        inbox.push(1);
        inbox.push(2);
        frame();
        expect(got).toEqual([1, "chunk-of-1", 2, "chunk-of-2"]);
    });

    it("a throw in afterHandOn does not lose the messages left after a slice", async () => {
        const got: number[] = [];
        let throwOnce = true;
        const inbox = createStreamInbox<number>(
            "blk",
            (n) => {
                got.push(n);
                clock += 1;
            },
            undefined,
            () => {
                if (throwOnce) {
                    throwOnce = false;
                    throw new Error("the queue's flush failed");
                }
            },
        );
        for (let i = 0; i < 100; i++) inbox.push(i);
        const errors: unknown[] = [];
        const onError = (e: unknown) => void errors.push(e);
        process.on("uncaughtException", onError);
        frame(); // the scheduler reports the throw on a microtask; the messages are what matter here
        await Promise.resolve();
        process.off("uncaughtException", onError);
        const first = got.length;
        expect(errors).toHaveLength(1);
        expect(first).toBeLessThan(100);
        expect(inbox.size()).toBe(100 - first);
        // ...and they are handed on in the end, without another message to wake the inbox
        let n = 0;
        while (frames.length > 0 && n++ < 50) frame();
        expect(got).toEqual(Array.from({ length: 100 }, (_, i) => i));
    });

    it("gives afterHandOn the slice, so the queue it lands does not run past it", () => {
        const seen: (boolean | undefined)[] = [];
        const inbox = createStreamInbox<number>("blk", () => {}, undefined, (shouldYield) => void seen.push(shouldYield?.()));
        inbox.push(1);
        frame();
        inbox.push(2);
        inbox.flushNow();
        expect(seen[0]).toBe(false); // inside a slice, with time left
        expect(seen[1]).toBeUndefined(); // flushNow has no slice
    });
});

describe("a hidden pane's backlog", () => {
    it("drains slice after slice a frame apart, not one slice per hidden-rate delay", () => {
        const got: number[] = [];
        const inbox = createStreamInbox<number>(
            "blk",
            (n) => {
                got.push(n);
                clock += 1;
            },
            () => "hidden",
        );
        for (let i = 0; i < 100; i++) inbox.push(i);
        const started = clock;
        advance(HIDDEN_DELAY_MS); // the first slice is due after the rate's delay
        const afterFirst = got.length;
        expect(afterFirst).toBeGreaterThan(0);
        expect(afterFirst).toBeLessThan(100);
        let n = 0;
        while (got.length < 100 && n++ < 20) frame();
        expect(got).toHaveLength(100);
        expect(clock - started).toBeLessThan(HIDDEN_DELAY_MS * 2); // the rest took frames, not 250 ms each
    });

    it("after a landing that throws, the next slice is also due at once", async () => {
        const got: number[] = [];
        let throwOnce = true;
        const inbox = createStreamInbox<number>(
            "blk",
            (n) => {
                got.push(n);
                clock += 1;
            },
            () => "hidden",
            () => {
                if (throwOnce) {
                    throwOnce = false;
                    throw new Error("the queue's flush failed");
                }
            },
        );
        for (let i = 0; i < 100; i++) inbox.push(i);
        const onError = () => {};
        process.on("uncaughtException", onError);
        advance(HIDDEN_DELAY_MS);
        await Promise.resolve();
        process.off("uncaughtException", onError);
        let n = 0;
        while (got.length < 100 && n++ < 20) frame();
        expect(got).toHaveLength(100);
    });
});
