// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one path a pane control (Minimize, Maximize, Close) takes, so the click paints first and everything else follows
 * (docs/specs/SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md §2 and §3, build step 2).
 *
 * - `runControl` runs the control's `apply` in the click: it writes the visible state, reads nothing from the page and
 *   awaits nothing, and is timed (`controlTiming.ts`).
 * - While `apply` runs, the layout does not send or move the caret in the same task. What it would do then, the intent
 *   flush to srv and the focus move, is handed to `afterControlPaint`, which runs it after the frame that draws the
 *   result, one step to a task, in the order asked. A step asked for twice before it runs (a second click) runs once,
 *   with the latest function, in its first place.
 * - A pane type or a handler adds work only as an after step. There is no before-paint hook.
 * - A step that throws is logged with its name and never stops the steps behind it.
 * - A step asked for during the steps of one frame waits for the next frame, so it never runs before its own paint.
 *
 * `scripts/check-instant-path.mjs` reads `controls/*.ts` for an await, a srv or host call, a layout read or a capture
 * outside an after step, and `controlPath.test.ts` proves the order.
 */

import { afterPaint } from "@/perf/instant-path";
import { timeControl, type ControlAction } from "../controlTiming";

/** How long to wait for a frame before running the steps anyway (a hidden window draws none). */
export const CONTROL_PAINT_FALLBACK_MS = 100;

export interface ControlQueueDeps {
    /** Calls `cb` once after the next frame is drawn, or after a fallback when frames do not come. */
    paint(cb: () => void): void;
    /** Calls `cb` in a task of its own. */
    task(cb: () => void): void;
    warn(message: string, error: unknown): void;
}

interface Step {
    scope: object;
    label: string;
    run: () => void;
    /** The paint count when it was asked for: it may run once a later paint has been counted. */
    paints: number;
}

export function createControlQueue(deps: ControlQueueDeps) {
    const steps: Step[] = [];
    let paints = 0;
    let waiting = false;
    let applying = 0;
    let serial = 0;

    function schedule(): void {
        if (waiting) return;
        waiting = true;
        deps.paint(() => {
            waiting = false;
            paints++;
            runNext();
        });
    }

    function runNext(): void {
        const head = steps[0];
        if (!head) return;
        if (head.paints >= paints) {
            // Asked for after the last paint was counted: its own paint is still to come.
            schedule();
            return;
        }
        steps.shift();
        try {
            head.run();
        } catch (error) {
            deps.warn(`[layout] after-paint control step "${head.label}" failed`, error);
        }
        if (steps.length > 0) deps.task(runNext);
    }

    /** Asks for `run` to happen after the paint when a control is applying, and now when none is. */
    function afterPaintOrNow(scope: object, label: string, run: () => void): void {
        if (applying === 0) {
            run();
            return;
        }
        const same = steps.find((s) => s.scope === scope && s.label === label);
        if (same) {
            same.run = run;
            same.paints = paints;
        } else {
            steps.push({ scope, label, run, paints });
        }
        schedule();
    }

    /** Runs `fn`, with every `afterPaintOrNow` made inside it held until after the next paint. */
    function deferring<T>(fn: () => T): T {
        applying++;
        try {
            return fn();
        } finally {
            applying--;
        }
    }

    /** Resolves in its place among the steps: after everything asked for before it, and after a paint. */
    function paintPassed(scope: object, label: string): Promise<void> {
        return new Promise((resolve) => {
            const unique = `${label}#${++serial}`;
            steps.push({ scope, label: unique, run: resolve, paints });
            schedule();
        });
    }

    return {
        afterPaintOrNow,
        deferring,
        paintPassed,
        pending: (): number => steps.length,
        isApplying: (): boolean => applying > 0,
    };
}

function realPaint(cb: () => void): void {
    let ran = false;
    const once = () => {
        if (ran) return;
        ran = true;
        cb();
    };
    afterPaint(once);
    // A hidden window runs no frames; the steps still have to happen.
    setTimeout(once, CONTROL_PAINT_FALLBACK_MS);
}

const queue = createControlQueue({
    paint: realPaint,
    task: (cb) => void setTimeout(cb, 0),
    warn: (message, error) => console.warn(message, error),
});

/**
 * Does `run` after the paint of the control being applied, or now when no control is. `scope` and `label` name the step:
 * the same pair asked for again before it runs replaces the first.
 */
export const afterControlPaint = queue.afterPaintOrNow;

/** Runs `fn` so that the `afterControlPaint` calls it makes are held until after the paint. `fn` must not await. */
export const deferToAfterPaint = queue.deferring;

/** Resolves once the next frame is drawn (or after the fallback when none comes). A close's own exit starts before it. */
export function controlFramePainted(): Promise<void> {
    return new Promise((resolve) => realPaint(resolve));
}

/** Resolves after a paint and after every step asked for before this call. A close's srv call waits on it. */
export const controlPaintPassed = queue.paintPassed;

/** The control's own work: what the click changes on screen. Nothing here reads the page, awaits or calls out. */
export interface ControlSpec {
    action: ControlAction;
    /** The pane's kind for the timing line; read from the store, never the page. */
    kind: () => string;
    apply: () => void;
}

/** Runs one control: `apply` in the click, timed, with the layout's send and focus move held until after the paint. */
export function runControl(spec: ControlSpec): void {
    timeControl(spec.action, spec.kind, () => {
        const result: unknown = queue.deferring(spec.apply);
        if (result != null && typeof (result as { then?: unknown }).then === "function") {
            console.error(`[layout] the ${spec.action} control's apply returned a promise: it must write the state and return`);
        }
    });
}
