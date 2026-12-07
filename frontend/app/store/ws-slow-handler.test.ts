// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import {
    SLOW_LISTENER_MS,
    SLOW_WS_HANDLER_MS,
    SLOW_WS_LOG_MAX,
    SLOW_WS_LOG_WINDOW_MS,
    commandForResponse,
    createSlowHandlerWatch,
    describeWsMessage,
    noteClosedRpc,
    noteListenerTime,
    noteOpenRpc,
} from "./ws-slow-handler";

const event = (name: string, scopes: string[], data?: unknown) => ({
    eventtype: "rpc",
    data: { command: "eventrecv", data: { event: name, scopes, data } },
});

describe("describeWsMessage", () => {
    it("names an event, the block it is scoped to, and the items it carries", () => {
        const line = describeWsMessage(event("objects:updated", ["workspace:w1", "block:abcdef0123456789"], [1, 2, 3]), 9000);
        expect(line).toBe("kind=event:objects:updated block=block:abcdef0123456789 items=3 size=9000");
    });

    it("counts the updates of an event that carries them in a list field", () => {
        const line = describeWsMessage(event("objects:updated", [], { updates: [{}, {}] }), 10);
        expect(line).toContain("items=2");
    });

    it("names an RPC request by its command, and a response by its id", () => {
        expect(describeWsMessage({ eventtype: "rpc", data: { command: "getfullconfig", reqid: "r-1" } }, 5)).toBe(
            "kind=rpc:getfullconfig reqid=r-1 size=5"
        );
        expect(describeWsMessage({ eventtype: "rpc", data: { resid: "r-1", cont: true } }, 7)).toBe(
            "kind=rpc-response resid=r-1 cont size=7"
        );
    });

    it("says unknown for a message it cannot place, and never throws on junk", () => {
        expect(describeWsMessage({ eventtype: "rpc", data: {} }, 1)).toBe("kind=unknown size=1");
        expect(describeWsMessage(null, 0)).toBe("kind=unknown size=0");
        expect(describeWsMessage("text", 4)).toBe("kind=unknown size=4");
    });

    it("carries none of the message's content", () => {
        const line = describeWsMessage(event("x", ["block:b1"], { secret: "hunter2" }), 30);
        expect(line).not.toContain("hunter2");
    });
});

/** A clock the test moves, and the task the watch queues, which it runs by hand. */
function fakeClock() {
    let t = 1000;
    const queued: (() => void)[] = [];
    const lines: string[] = [];
    return {
        clock: {
            now: () => t,
            afterTask: (fn: () => void) => queued.push(fn),
            log: (line: string) => lines.push(line),
        },
        advance: (ms: number) => (t += ms),
        runTask: () => queued.splice(0).forEach((fn) => fn()),
        lines,
    };
}

describe("createSlowHandlerWatch", () => {
    it("logs a message handled in SLOW_WS_HANDLER_MS or more, with its sync time and total", () => {
        const f = fakeClock();
        const watch = createSlowHandlerWatch(f.clock);
        const start = f.clock.now();
        f.advance(120); // the listener
        watch(start, event("objects:updated", ["block:b1"]), 500);
        f.advance(200); // what resumed after it, in the same task
        f.runTask();
        expect(f.lines).toEqual([
            "[perf] slow-ws-handler total=320ms sync=120ms kind=event:objects:updated block=block:b1 size=500",
        ]);
    });

    it("says nothing for a message under the threshold", () => {
        const f = fakeClock();
        const watch = createSlowHandlerWatch(f.clock);
        const start = f.clock.now();
        f.advance(SLOW_WS_HANDLER_MS - 1);
        watch(start, event("x", []), 1);
        f.runTask();
        expect(f.lines).toEqual([]);
    });

    it("names a message of SLOW_WS_HANDLER_MS: the 40 to 200 ms messages of a long frame are in the log, not only the rare slow one", () => {
        const f = fakeClock();
        const watch = createSlowHandlerWatch(f.clock);
        const start = f.clock.now();
        f.advance(SLOW_WS_HANDLER_MS);
        watch(start, event("agent:stream", ["block:b1"]), 1);
        f.runTask();
        expect(f.lines).toHaveLength(1);
        expect(f.lines[0]).toContain(`total=${SLOW_WS_HANDLER_MS}ms`);
    });

    it("counts a 28 s message as one line, not a flood", () => {
        const f = fakeClock();
        const watch = createSlowHandlerWatch(f.clock);
        const start = f.clock.now();
        f.advance(27_870);
        watch(start, event("objects:updated", []), 1);
        f.runTask();
        expect(f.lines).toHaveLength(1);
        expect(f.lines[0]).toContain("total=27870ms");
    });

    describe("the slowest listener", () => {
        const slowMessage = (f: ReturnType<typeof fakeClock>, watch: ReturnType<typeof createSlowHandlerWatch>) => {
            const start = f.clock.now();
            f.advance(SLOW_WS_HANDLER_MS);
            watch(start, event("agent:process-added", ["block:b1"]), 341);
            f.runTask();
        };

        it("names the slowest subscriber of the message, by its event, scope and the start of its code", () => {
            const f = fakeClock();
            const watch = createSlowHandlerWatch(f.clock);
            noteListenerTime(80, "agent:process-added", "block:b1", () => "a quick one");
            noteListenerTime(1900, "agent:process-added", undefined, function refreshSwarmRows() {
                return 1;
            });
            noteListenerTime(300, "agent:process-added", "block:b2", () => 2);
            slowMessage(f, watch);
            expect(f.lines).toHaveLength(1);
            expect(f.lines[0]).toContain("slowest-listener=1900ms event=agent:process-added source=");
            expect(f.lines[0]).toContain("refreshSwarmRows");
            expect(f.lines[0]).not.toContain("scope=block:b2");
        });

        it("ignores a subscriber under the listener threshold, and starts over for the next message", () => {
            const f = fakeClock();
            const watch = createSlowHandlerWatch(f.clock);
            noteListenerTime(SLOW_LISTENER_MS - 1, "x", undefined, () => 0);
            slowMessage(f, watch);
            expect(f.lines[0]).not.toContain("slowest-listener");
            noteListenerTime(400, "y", "block:b1", () => 0);
            slowMessage(f, watch);
            f.advance(SLOW_WS_LOG_WINDOW_MS);
            slowMessage(f, watch);
            expect(f.lines[1]).toContain("slowest-listener=400ms event=y scope=block:b1");
            expect(f.lines[2]).not.toContain("slowest-listener");
        });

        it("quotes at most the start of the code, on one line", () => {
            const f = fakeClock();
            const watch = createSlowHandlerWatch(f.clock);
            noteListenerTime(500, "z", undefined, () => {
                const aVeryLongNamedValue = "x".repeat(10);
                return `${aVeryLongNamedValue}-${aVeryLongNamedValue}-${aVeryLongNamedValue}-${aVeryLongNamedValue}`;
            });
            slowMessage(f, watch);
            const source = f.lines[0].split("source=")[1];
            expect(source).not.toContain("\n");
            expect(JSON.parse(source).length).toBeLessThanOrEqual(100);
        });
    });

    it("names a message whose time is in work that ran after it, however many microtask generations deep", () => {
        // 5 ms in the listener, then 3.4 s in continuations of continuations: the frame at window start of 2026-12-06.
        const f = fakeClock();
        const watch = createSlowHandlerWatch(f.clock);
        const start = f.clock.now();
        f.advance(5);
        watch(start, { eventtype: "rpc", data: { resid: "r-9", cont: true } }, 40_000, { command: "getfullconfig" });
        f.advance(3_400);
        f.runTask();
        expect(f.lines).toEqual([
            "[perf] slow-ws-handler total=3405ms sync=5ms kind=rpc-response resid=r-9 cmd=getfullconfig cont size=40000",
        ]);
    });

    it("does not charge a message with the time of the one handled after it", () => {
        const f = fakeClock();
        const watch = createSlowHandlerWatch(f.clock);
        const first = f.clock.now();
        f.advance(10);
        watch(first, event("quick", []), 1);
        f.advance(10); // the first message's task is over; the next one begins here
        const second = f.clock.now();
        f.advance(500);
        watch(second, event("heavy", []), 1);
        f.runTask();
        expect(f.lines).toHaveLength(1);
        expect(f.lines[0]).toContain("kind=event:heavy");
        expect(f.lines[0]).toContain("total=500ms");
    });

    it("names a message that was slow before the next one began, from that message's start", () => {
        const f = fakeClock();
        const watch = createSlowHandlerWatch(f.clock);
        const first = f.clock.now();
        f.advance(10);
        watch(first, event("slow-after", []), 1);
        f.advance(300); // continuations of the first message
        const second = f.clock.now();
        watch(second, event("quick", []), 1);
        f.runTask();
        expect(f.lines).toHaveLength(1);
        expect(f.lines[0]).toContain("kind=event:slow-after");
        expect(f.lines[0]).toContain("total=310ms sync=10ms");
    });

    it("queues one task however many messages arrive before it runs", () => {
        let tasks = 0;
        const f = fakeClock();
        const watch = createSlowHandlerWatch({
            ...f.clock,
            afterTask: (fn) => {
                tasks++;
                f.clock.afterTask(fn);
            },
        });
        for (let i = 0; i < 50; i++) watch(f.clock.now(), event("x", []), 1);
        expect(tasks).toBe(1);
    });

    it("puts the parse on the line when the parse was slow, and not otherwise", () => {
        const f = fakeClock();
        const watch = createSlowHandlerWatch(f.clock);
        const start = f.clock.now();
        f.advance(2_000);
        watch(start, null, 90_000_000, { parseMs: 1_990 });
        f.runTask();
        expect(f.lines[0]).toBe("[perf] slow-ws-handler total=2000ms sync=2000ms parse=1990ms kind=unknown size=90000000");
        f.advance(SLOW_WS_LOG_WINDOW_MS);
        const next = f.clock.now();
        f.advance(60);
        watch(next, event("x", []), 1, { parseMs: 1 });
        f.runTask();
        expect(f.lines[1]).not.toContain("parse=");
    });

    describe("on the real event loop", () => {
        afterEach(() => vi.restoreAllMocks());

        const busy = (ms: number) => {
            const end = performance.now() + ms;
            while (performance.now() < end) {
                /* spin */
            }
        };

        it("names a message whose slow part is three microtask generations after the listener", async () => {
            const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
            const watch = createSlowHandlerWatch();
            const start = performance.now();
            // What an awaited response does: the listener resolves a promise, whose continuation resolves another...
            Promise.resolve().then(() =>
                Promise.resolve().then(() => Promise.resolve().then(() => busy(SLOW_WS_HANDLER_MS + 40)))
            );
            watch(start, event("objects:updated", ["block:b1"]), 12);
            await new Promise((r) => setTimeout(r, SLOW_WS_HANDLER_MS + 200));
            const lines = warn.mock.calls.map((c) => String(c[0])).filter((l) => l.includes("slow-ws-handler"));
            expect(lines).toHaveLength(1);
            expect(lines[0]).toMatch(/total=\d+ms sync=\d+ms kind=event:objects:updated/);
            const total = Number(/total=(\d+)ms/.exec(lines[0])![1]);
            const sync = Number(/sync=(\d+)ms/.exec(lines[0])![1]);
            expect(total).toBeGreaterThanOrEqual(SLOW_WS_HANDLER_MS + 40);
            expect(sync).toBeLessThan(SLOW_WS_HANDLER_MS);
        });
    });

    it("says which call a response answers, until the request is closed", () => {
        noteOpenRpc("req-1", "getfullconfig");
        expect(commandForResponse({ eventtype: "rpc", data: { resid: "req-1" } })).toBe("getfullconfig");
        expect(commandForResponse({ eventtype: "rpc", data: { resid: "other" } })).toBeUndefined();
        expect(commandForResponse(null)).toBeUndefined();
        noteClosedRpc("req-1");
        expect(commandForResponse({ eventtype: "rpc", data: { resid: "req-1" } })).toBeUndefined();
    });

    it("logs at most SLOW_WS_LOG_MAX lines in a window, and says how many it left out in the next", () => {
        const f = fakeClock();
        const watch = createSlowHandlerWatch(f.clock);
        const slow = () => {
            const start = f.clock.now();
            f.advance(SLOW_WS_HANDLER_MS);
            watch(start, event("x", []), 1);
            f.runTask();
        };
        for (let i = 0; i < SLOW_WS_LOG_MAX + 5; i++) slow();
        expect(f.lines).toHaveLength(SLOW_WS_LOG_MAX);
        f.advance(SLOW_WS_LOG_WINDOW_MS);
        slow();
        expect(f.lines).toHaveLength(SLOW_WS_LOG_MAX + 1);
        expect(f.lines.at(-1)).toContain("(+5 slow messages not logged)");
    });
});
