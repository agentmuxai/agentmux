// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    CONTROL_BUDGET_MS,
    CONTROL_FRAME_BUDGET_MS,
    CONTROL_GIVE_UP_MS,
    CONTROL_TRACE_MAX,
    CONTROL_WINDOW_MS,
    createControlTimer,
    type ControlTimerDeps,
} from "./controlTiming";

/** A clock the test moves: `frames` fire in order when `runFrames` is called, each at the time given. */
function harness(opts: { clickAt?: number | null; worst?: number | null; hidden?: boolean } = {}) {
    let now = 1000;
    const frames: ((t: number) => void)[] = [];
    const timers: { cb: () => void; ms: number }[] = [];
    const logs: { level: string; line: string }[] = [];
    const deps: ControlTimerDeps = {
        now: () => now,
        clickAt: () => (opts.clickAt === undefined ? 1000 : opts.clickAt),
        frame: (cb) => {
            if (opts.hidden) return false;
            frames.push(cb);
            return true;
        },
        later: (cb, ms) => void timers.push({ cb, ms }),
        worstFrame: () => (opts.worst === undefined ? 0 : opts.worst),
        log: (level, line) => void logs.push({ level, line }),
    };
    return {
        timer: createControlTimer(deps),
        logs,
        timers,
        advance: (ms: number) => void (now += ms),
        /** Runs the next queued frame as a frame that starts at `at`. */
        runFrame: (at: number) => frames.shift()?.(at),
        pending: () => frames.length,
        fireTimers: () => timers.splice(0).forEach((t) => t.cb()),
    };
}

describe("the control click-to-paint line", () => {
    it("runs the handler in the call, before any frame, and records nothing until the second frame", () => {
        const h = harness();
        const order: string[] = [];
        h.timer.time("minimize", () => "terminal", () => order.push("handler"));
        expect(order).toEqual(["handler"]);
        expect(h.pending()).toBe(1);
        h.runFrame(1016);
        expect(h.logs).toHaveLength(0);
        h.runFrame(1033);
        expect(h.timers).toHaveLength(1);
        h.fireTimers();
        expect(h.logs).toHaveLength(1);
    });

    it("measures from the click's own timestamp, and names the input delay and the handler", () => {
        const h = harness({ clickAt: 970 });
        h.timer.time("maximize", () => "agent", () => h.advance(14)); // the handler began 30 ms after the click and took 14
        h.runFrame(1020);
        h.runFrame(1040);
        h.fireTimers();
        expect(h.logs[0]).toEqual({
            level: "info",
            line: "[perf] control click-to-paint action=maximize pane-kind=agent ms=70 input-delay-ms=30 handler-ms=14 worst-frame-ms=0",
        });
    });

    it("measures from the handler's start when there is no click event (a shortcut or a menu)", () => {
        const h = harness({ clickAt: null });
        h.timer.time("close", () => "editor", () => {});
        h.runFrame(1010);
        h.runFrame(1030);
        h.fireTimers();
        expect(h.logs[0].line).toContain("ms=30 input-delay-ms=0");
    });

    it("waits out the rest of the 300 ms window before it looks for the worst frame", () => {
        const h = harness();
        h.timer.time("minimize", () => "terminal", () => {});
        h.runFrame(1016);
        h.runFrame(1040);
        expect(h.timers[0].ms).toBe(CONTROL_WINDOW_MS - 40);
    });

    it("is a warning over the budget, and an info line at or under it", () => {
        const slow = harness();
        slow.timer.time("minimize", () => "terminal", () => {});
        slow.runFrame(1050);
        slow.runFrame(1000 + CONTROL_BUDGET_MS + 1);
        slow.fireTimers();
        expect(slow.logs[0].level).toBe("warn");

        const ok = harness();
        ok.timer.time("minimize", () => "terminal", () => {});
        ok.runFrame(1050);
        ok.runFrame(1000 + CONTROL_BUDGET_MS);
        ok.fireTimers();
        expect(ok.logs[0].level).toBe("info");
    });

    it("is a warning when a frame in the window was long, and says n/a when the browser reports none", () => {
        const long = harness({ worst: CONTROL_FRAME_BUDGET_MS + 1 });
        long.timer.time("close", () => "agent", () => {});
        long.runFrame(1010);
        long.runFrame(1030);
        long.fireTimers();
        expect(long.logs[0].level).toBe("warn");
        expect(long.logs[0].line).toContain("worst-frame-ms=51");

        const none = harness({ worst: null });
        none.timer.time("close", () => "agent", () => {});
        none.runFrame(1010);
        none.runFrame(1030);
        none.fireTimers();
        expect(none.logs[0]).toMatchObject({ level: "info" });
        expect(none.logs[0].line).toContain("worst-frame-ms=n/a");
    });

    it("still records a click whose handler threw, and lets the error through", () => {
        const h = harness();
        expect(() =>
            h.timer.time("close", () => "terminal", () => {
                throw new Error("boom");
            })
        ).toThrow("boom");
        h.runFrame(1010);
        h.runFrame(1030);
        h.fireTimers();
        expect(h.logs).toHaveLength(1);
    });

    it("records nothing in a hidden window, and drops a click whose frames came long after", () => {
        const hidden = harness({ hidden: true });
        hidden.timer.time("minimize", () => "terminal", () => {});
        expect(hidden.pending()).toBe(0);
        expect(hidden.logs).toHaveLength(0);

        const late = harness();
        late.timer.time("minimize", () => "terminal", () => {});
        late.runFrame(1010);
        late.runFrame(1000 + CONTROL_GIVE_UP_MS + 1);
        late.fireTimers();
        expect(late.logs).toHaveLength(0);
    });

    it("keeps the last 50 lines, and reads the pane kind before the handler runs, cleaned, with a fallback", () => {
        const h = harness();
        for (let i = 0; i < CONTROL_TRACE_MAX + 5; i++) {
            h.timer.time("minimize", () => "terminal", () => {});
            h.runFrame(1010);
            h.runFrame(1030);
        }
        h.fireTimers();
        expect(h.timer.lines()).toHaveLength(CONTROL_TRACE_MAX);

        const k = harness();
        let kind = "agent";
        k.timer.time("close", () => kind, () => {
            kind = "gone"; // a close removes the pane: the kind was already read
        });
        k.timer.time("close", () => {
            throw new Error("no block");
        }, () => {});
        k.timer.time("close", () => "we ird/kind!!", () => {});
        for (let i = 0; i < 3; i++) {
            k.runFrame(1010);
            k.runFrame(1030);
        }
        k.fireTimers();
        const lines = k.logs.map((l) => l.line);
        expect(lines[0]).toContain("pane-kind=agent ");
        expect(lines[1]).toContain("pane-kind=unknown ");
        expect(lines[2]).toContain("pane-kind=weirdkind ");
    });
});
