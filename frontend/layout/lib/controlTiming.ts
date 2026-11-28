// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How long a pane control takes from the click to the frame that shows its result: one line per click, so an installed
 * build says for itself whether Minimize, Maximize or Close was slow and where the time was
 * (docs/specs/SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md §3(c), build step 1).
 *
 *   [perf] control click-to-paint action=minimize pane-kind=terminal ms=38 input-delay-ms=2 handler-ms=14 worst-frame-ms=0
 *
 * `ms` is from the click's own timestamp to the start of the second frame after the handler ran (the first frame draws
 * the new state, the second starts once it is on screen). `input-delay-ms` is how long the click waited before the
 * handler began (the page was busy), `handler-ms` is the handler itself, run inside the click, and `worst-frame-ms` is the
 * longest animation frame that started in the 300 ms after the click (`n/a` where the browser reports none). A line is
 * `console.info` at or under the budget and `console.warn` over it, and the last 50 are kept as `__controlTrace()`.
 *
 * Limit: a Close of a browser or an agent pane waits for its leave-prompt or busy-agent confirm before the pane leaves
 * (the spec's §1.3), and the timer sees only the synchronous start of it, so that `ms` is the click's own cost and not the
 * time to the pane going; read a `close` line with `pane-kind=browser`, `web` or `agent` as "the click was handled", not "the pane left".
 *
 * It observes and changes nothing: the handler is called as before, in the same task. It reads no layout (the pane kind
 * is read from the store) and never awaits. The budget is the spec's starting point, to be changed after a week of lines.
 */

export const CONTROL_TRACE_MAX = 50;
/** Click to the frame that shows the result, in ms: over it the line is a warning. */
export const CONTROL_BUDGET_MS = 100;
/** The longest animation frame in the window after the click, in ms: over it the line is a warning. */
export const CONTROL_FRAME_BUDGET_MS = 50;
/** The window after the click in which the worst frame is looked for. */
export const CONTROL_WINDOW_MS = 300;
/** A click whose frames did not come within this long (a hidden or frozen window) is not recorded. */
export const CONTROL_GIVE_UP_MS = 5000;

export type ControlAction = "minimize" | "maximize" | "close";

export interface ControlLine {
    action: ControlAction;
    paneKind: string;
    ms: number;
    inputDelayMs: number;
    handlerMs: number;
    /** Null where the browser does not report long animation frames. */
    worstFrameMs: number | null;
    over: boolean;
    text: string;
}

export interface ControlTimerDeps {
    now(): number;
    /** The timestamp of the click being dispatched, else null. */
    clickAt(): number | null;
    /** Runs `cb` at the next animation frame with its start time; false when frames do not run (a hidden window). */
    frame(cb: (t: number) => void): boolean;
    later(cb: () => void, ms: number): void;
    /** The longest long animation frame that started in `[from, to]`, or null when none are reported. */
    worstFrame(from: number, to: number): number | null;
    log(level: "info" | "warn", line: string): void;
}

export function createControlTimer(deps: ControlTimerDeps) {
    const ring: string[] = [];

    /** Runs `run` (the control's handler) as it is and records its click-to-paint line. `kind` is read before it runs. */
    function time(action: ControlAction, kind: () => string, run: () => void): void {
        const clickAt = deps.clickAt();
        const paneKind = safeKind(kind);
        const started = deps.now();
        const t0 = clickAt ?? started;
        try {
            run();
        } finally {
            const handlerMs = deps.now() - started;
            observe(action, paneKind, t0, started - t0, handlerMs);
        }
    }

    function observe(action: ControlAction, paneKind: string, t0: number, inputDelayMs: number, handlerMs: number): void {
        deps.frame(() => {
            deps.frame((t) => {
                const ms = t - t0;
                if (ms > CONTROL_GIVE_UP_MS) return;
                deps.later(() => finish(action, paneKind, t0, ms, inputDelayMs, handlerMs), Math.max(0, CONTROL_WINDOW_MS - ms));
            });
        });
    }

    function finish(action: ControlAction, paneKind: string, t0: number, ms: number, inputDelayMs: number, handlerMs: number): void {
        const worst = deps.worstFrame(t0, t0 + CONTROL_WINDOW_MS);
        const over = ms > CONTROL_BUDGET_MS || (worst != null && worst > CONTROL_FRAME_BUDGET_MS);
        const r = (n: number) => Math.round(Math.max(0, n));
        const text =
            `[perf] control click-to-paint action=${action} pane-kind=${paneKind} ms=${r(ms)} input-delay-ms=${r(inputDelayMs)} ` +
            `handler-ms=${r(handlerMs)} worst-frame-ms=${worst == null ? "n/a" : r(worst)}`;
        ring.push(text);
        if (ring.length > CONTROL_TRACE_MAX) ring.shift();
        deps.log(over ? "warn" : "info", text);
    }

    return { time, lines: (): string[] => [...ring] };
}

function safeKind(kind: () => string): string {
    try {
        return kind().replace(/[^a-z0-9_-]/gi, "").slice(0, 24) || "unknown";
    } catch {
        return "unknown";
    }
}

// ---- the browser's own clock ----

const longFrames: { start: number; duration: number }[] = [];
let observing: boolean | null = null;

/** Starts remembering long animation frames, once; false where the browser does not report them. */
function observeLongFrames(): boolean {
    if (observing != null) return observing;
    observing = false;
    try {
        if (typeof PerformanceObserver === "undefined" || !PerformanceObserver.supportedEntryTypes?.includes("long-animation-frame")) return false;
        new PerformanceObserver((list) => {
            for (const e of list.getEntries()) longFrames.push({ start: e.startTime, duration: e.duration });
            if (longFrames.length > 64) longFrames.splice(0, longFrames.length - 64);
        }).observe({ type: "long-animation-frame", buffered: false });
        observing = true;
    } catch {
        observing = false;
    }
    return observing;
}

const realDeps: ControlTimerDeps = {
    now: () => performance.now(),
    clickAt: () => {
        // The click being dispatched (Solid's delegated handlers run inside it); none for a call from a shortcut or a menu.
        const e = (globalThis as { event?: Event }).event;
        return e && typeof e.timeStamp === "number" && e.timeStamp > 0 ? e.timeStamp : null;
    },
    frame: (cb) => {
        if (typeof requestAnimationFrame !== "function" || (typeof document !== "undefined" && document.hidden)) return false;
        requestAnimationFrame(cb);
        return true;
    },
    later: (cb, ms) => void setTimeout(cb, ms),
    worstFrame: (from, to) => {
        if (!observeLongFrames()) return null;
        let worst = 0;
        for (const f of longFrames) if (f.start >= from && f.start <= to) worst = Math.max(worst, f.duration);
        return worst;
    },
    log: (level, line) => (level === "warn" ? console.warn(line) : console.info(line)),
};

export const controlTimer = createControlTimer(realDeps);

/** Times a pane control's handler; call it from the handler's own entry point, in the click. */
export function timeControl(action: ControlAction, kind: () => string, run: () => void): void {
    observeLongFrames(); // so the frames of this click are remembered
    controlTimer.time(action, kind, run);
}

(globalThis as { __controlTrace?: () => string[] }).__controlTrace = () => controlTimer.lines();
