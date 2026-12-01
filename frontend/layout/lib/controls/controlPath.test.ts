// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The order a control's steps run in, against a fake frame and a fake task clock. */

import { describe, expect, it } from "vitest";
import { createControlQueue } from "./controlPath";

/** A queue whose frames and tasks happen when the test says so. */
function rig() {
    let framePending: (() => void) | null = null;
    const tasks: (() => void)[] = [];
    const warnings: string[] = [];
    const log: string[] = [];
    const q = createControlQueue({
        paint: (cb) => {
            framePending = cb;
        },
        task: (cb) => void tasks.push(cb),
        warn: (message) => warnings.push(message),
    });
    return {
        q,
        log,
        warnings,
        /** The frame is drawn: the steps asked for before it may run. */
        paint: () => {
            const cb = framePending;
            framePending = null;
            cb?.();
        },
        /** Runs the next queued task. */
        task: () => tasks.shift()?.(),
        pendingTasks: () => tasks.length,
        framePending: () => framePending != null,
    };
}

/** Frame, then every task that follows it, until nothing is left. */
function drain(r: ReturnType<typeof rig>) {
    for (let guard = 0; guard < 50 && (r.framePending() || r.pendingTasks() > 0); guard++) {
        if (r.framePending()) r.paint();
        else r.task();
    }
}

describe("control queue", () => {
    it("runs a step at once when no control is applying", () => {
        const r = rig();
        r.q.afterPaintOrNow({}, "flush", () => r.log.push("flush"));
        expect(r.log).toEqual(["flush"]);
        expect(r.framePending()).toBe(false);
    });

    it("holds a step asked for while a control applies until after the frame, and runs it then", () => {
        const r = rig();
        const scope = {};
        r.q.deferring(() => {
            r.log.push("apply");
            r.q.afterPaintOrNow(scope, "flush", () => r.log.push("flush"));
        });
        expect(r.log).toEqual(["apply"]);
        expect(r.q.pending()).toBe(1);
        r.paint();
        expect(r.log).toEqual(["apply", "flush"]);
    });

    it("a deliberately slow step does not delay the paint: the frame comes before it starts", () => {
        const r = rig();
        let stepStartedBeforePaint = false;
        let painted = false;
        r.q.deferring(() => {
            r.q.afterPaintOrNow({}, "slow", () => {
                stepStartedBeforePaint = !painted;
                const until = Date.now() + 50;
                while (Date.now() < until) {
                    /* a 50 ms step */
                }
            });
        });
        expect(r.log).toEqual([]);
        painted = true;
        r.paint();
        expect(stepStartedBeforePaint).toBe(false);
    });

    it("runs steps in the order asked, one to a task", () => {
        const r = rig();
        const scope = {};
        r.q.deferring(() => {
            r.q.afterPaintOrNow(scope, "a", () => r.log.push("a"));
            r.q.afterPaintOrNow(scope, "b", () => r.log.push("b"));
            r.q.afterPaintOrNow(scope, "c", () => r.log.push("c"));
        });
        r.paint();
        expect(r.log).toEqual(["a"]);
        r.task();
        expect(r.log).toEqual(["a", "b"]);
        r.task();
        expect(r.log).toEqual(["a", "b", "c"]);
        expect(r.pendingTasks()).toBe(0);
    });

    it("a step asked for twice before it runs runs once, with the later function, in its first place", () => {
        const r = rig();
        const scope = {};
        r.q.deferring(() => {
            r.q.afterPaintOrNow(scope, "flush", () => r.log.push("flush 1"));
            r.q.afterPaintOrNow(scope, "focus", () => r.log.push("focus"));
        });
        r.q.deferring(() => r.q.afterPaintOrNow(scope, "flush", () => r.log.push("flush 2")));
        drain(r);
        expect(r.log).toEqual(["flush 2", "focus"]);
    });

    it("the same label in two scopes (two windows' layouts) is two steps", () => {
        const r = rig();
        r.q.deferring(() => {
            r.q.afterPaintOrNow({}, "flush", () => r.log.push("one"));
            r.q.afterPaintOrNow({}, "flush", () => r.log.push("two"));
        });
        drain(r);
        expect(r.log).toEqual(["one", "two"]);
    });

    it("a step that throws is named and the steps behind it still run", () => {
        const r = rig();
        r.q.deferring(() => {
            r.q.afterPaintOrNow({}, "bad", () => {
                throw new Error("boom");
            });
            r.q.afterPaintOrNow({}, "good", () => r.log.push("good"));
        });
        drain(r);
        expect(r.log).toEqual(["good"]);
        expect(r.warnings).toHaveLength(1);
        expect(r.warnings[0]).toContain('"bad"');
    });

    it("a step asked for while the steps of a frame run waits for the next frame", () => {
        const r = rig();
        const scope = {};
        r.q.deferring(() => {
            r.q.afterPaintOrNow(scope, "first", () => {
                r.log.push("first");
                // A second click lands between two steps of the frame: its own paint is still to come.
                r.q.deferring(() => r.q.afterPaintOrNow(scope, "second click", () => r.log.push("second click")));
            });
            r.q.afterPaintOrNow(scope, "second", () => r.log.push("second"));
        });
        r.paint();
        r.task();
        expect(r.log).toEqual(["first", "second"]);
        r.task();
        expect(r.log).toEqual(["first", "second"]); // not before the frame that draws the second click
        expect(r.framePending()).toBe(true);
        r.paint();
        expect(r.log).toEqual(["first", "second", "second click"]);
    });

    it("a step asked for in the click, after an earlier step's frame was already counted, waits for its own", () => {
        const r = rig();
        const scope = {};
        r.q.deferring(() => r.q.afterPaintOrNow(scope, "one", () => r.log.push("one")));
        r.paint();
        expect(r.log).toEqual(["one"]);
        r.q.deferring(() => r.q.afterPaintOrNow(scope, "two", () => r.log.push("two")));
        expect(r.log).toEqual(["one"]);
        r.paint();
        expect(r.log).toEqual(["one", "two"]);
    });

    it("paintPassed resolves after the steps asked for before it, and after a frame", async () => {
        const r = rig();
        const scope = {};
        let resolved = false;
        r.q.deferring(() => r.q.afterPaintOrNow(scope, "flush", () => r.log.push("flush")));
        const passed = r.q.paintPassed(scope, "closePane").then(() => {
            resolved = true;
            r.log.push("closePane");
        });
        await Promise.resolve();
        expect(resolved).toBe(false);
        drain(r);
        await passed;
        expect(r.log).toEqual(["flush", "closePane"]);
    });

    it("deferring returns what its function returns and is not left on when it throws", () => {
        const r = rig();
        expect(r.q.deferring(() => 7)).toBe(7);
        expect(() =>
            r.q.deferring(() => {
                throw new Error("x");
            })
        ).toThrow("x");
        expect(r.q.isApplying()).toBe(false);
        r.q.afterPaintOrNow({}, "now", () => r.log.push("now"));
        expect(r.log).toEqual(["now"]);
    });
});
