// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// One home for the gestures that must feel instant (the command palette first): the work that follows the frame
// that shows the result, the timing of a gesture from the press to that frame, and the line that says so in the log.
//
// Words. Before-paint work is what runs in the gesture's own task or in the frame it lands in; after-paint work is
// queued here and runs after that frame is drawn, one step to a task. A gesture's before-paint code reads nothing from
// the page and awaits nothing; everything else is an after-paint step. `scripts/check-instant-path.mjs` and a test
// of the real palette keep that so (docs/reports/REPORT_COMMAND_PALETTE_INSTANT_AUDIT_2026_11_28.md §4).

/** The budgets, the front door's proposal: the result painted within this of the press; no frame longer than this after it. */
export const INSTANT_FIRST_PAINT_MS = 100;
export const INSTANT_WORST_FRAME_MS = 50;
/** How long `afterPaint` waits for a frame before it runs anyway: Chromium draws none in a hidden or covered window. */
const NO_FRAME_MS = 250;
/** How long after the paint the frames are watched for the worst one. */
const INSTANT_WATCH_MS = 300;

/**
 * Runs `cb` after the next frame is drawn: a requestAnimationFrame (before the draw), then a task queued from it (after
 * it). Where no frame comes (a hidden window) a timer runs it after `NO_FRAME_MS`, so what waits on it is not held until
 * the window is shown again. Callbacks run in the order they were asked for, so a step that must follow another is asked
 * for after it. Returns what cancels it.
 */
export function afterPaint(cb: () => void): () => void {
    if (typeof requestAnimationFrame === "undefined") {
        // No frames to wait for (a test, a worker): the next task.
        const t = setTimeout(cb, 0);
        return () => clearTimeout(t);
    }
    let live = true;
    let channel: MessageChannel | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const cancel = (): void => {
        live = false;
        cancelAnimationFrame(frame);
        clearTimeout(noFrame);
        clearTimeout(timer);
        channel?.port1.close();
    };
    const run = (): void => {
        if (!live) return;
        cancel();
        cb();
    };
    const noFrame = setTimeout(run, NO_FRAME_MS);
    const frame = requestAnimationFrame(() => {
        if (!live) return;
        // A frame came: the callback follows it.
        clearTimeout(noFrame);
        if (typeof MessageChannel === "undefined") {
            timer = setTimeout(run, 0);
            return;
        }
        const ch = (channel = new MessageChannel());
        ch.port1.onmessage = run;
        ch.port2.postMessage(0);
    });
    return cancel;
}

/** One timed gesture, as the log line says it. */
interface InstantSample {
    surface: string;
    action: string;
    /** The press to the frame after the one that drew the result. */
    ms: number;
    /** The press to the start of the handler: the page was busy when it came. */
    inputDelayMs: number;
    /** The handler's own run. */
    handlerMs: number;
    /** The longest frame in the watch after the paint, or 0 when none was seen. */
    worstFrameMs: number;
    /** More fields the surface wants on its line, in order. */
    extra?: Readonly<Record<string, string | number>>;
    /** The end of the handler to the start of the next frame: what the press's own task still did (a microtask, a
     *  focus, a layout it forced) and any wait for the frame. Where `ms` is long and the handler is not, one of this
     *  and `frameMs` says which. */
    toFrameMs?: number;
    /** The start of that frame to the start of the one after it: the style, layout and paint that drew the result. */
    frameMs?: number;
}

/** `[perf] palette click-to-paint action=open ms=38 input-delay-ms=1 handler-ms=12 worst-frame-ms=16 items=94 to-frame-ms=4 frame-ms=20` */
export function formatInstantLine(s: InstantSample): string {
    const extra = Object.entries(s.extra ?? {}).map(([k, v]) => ` ${k}=${v}`).join("");
    return (
        `[perf] ${s.surface} click-to-paint action=${s.action} ms=${Math.round(s.ms)} input-delay-ms=${Math.round(s.inputDelayMs)}` +
        ` handler-ms=${Math.round(s.handlerMs)} worst-frame-ms=${Math.round(s.worstFrameMs)}${extra}` +
        (s.toFrameMs === undefined || s.frameMs === undefined ? "" : ` to-frame-ms=${Math.round(s.toFrameMs)} frame-ms=${Math.round(s.frameMs)}`)
    );
}

/** How a sample is judged: over either number it is a warning that names what to look at. */
interface InstantBudget {
    firstPaintMs: number;
    worstFrameMs: number;
}

const RING_SIZE = 50;
const ring: InstantSample[] = [];

/** The last 50 samples, newest last. Also at `window.__instantTrace()`. */
export function instantTrace(): readonly InstantSample[] {
    return ring.slice();
}

/**
 * Says what a sample found: `console.info` within the budget (when `quiet` is not set) and `console.warn` over it, the
 * warning naming which number went over. A sample is kept in the ring either way.
 */
function reportInstant(sample: InstantSample, budget: InstantBudget, opts?: { quiet?: boolean }): void {
    ring.push(sample);
    if (ring.length > RING_SIZE) ring.shift();
    const over: string[] = [];
    if (sample.ms > budget.firstPaintMs) over.push(`ms over ${budget.firstPaintMs}`);
    if (sample.worstFrameMs > budget.worstFrameMs) over.push(`worst-frame-ms over ${budget.worstFrameMs}`);
    if (over.length > 0) {
        const where = sample.inputDelayMs > budget.worstFrameMs ? "; the page was busy when the press came" : sample.handlerMs > budget.worstFrameMs ? "; the handler was slow" : "";
        console.warn(`${formatInstantLine(sample)} (${over.join(", ")}${where})`);
    } else if (!opts?.quiet) {
        console.info(formatInstantLine(sample));
    }
}

/** What a timer reads: the clock, the frame, and a timeout, so a test can drive them. */
export interface InstantClock {
    now: () => number;
    raf: (cb: () => void) => void;
    timeout: (cb: () => void, ms: number) => void;
}

const realClock: InstantClock = {
    now: () => performance.now(),
    raf: (cb) => requestAnimationFrame(() => cb()),
    timeout: (cb, ms) => void setTimeout(cb, ms),
};

/** The timestamp of the event being dispatched, when there is one and it is recent. */
function currentEventTime(now: number): number | undefined {
    const ev = typeof window !== "undefined" ? (window as unknown as { event?: Event }).event : undefined;
    const t = ev?.timeStamp;
    return typeof t === "number" && t > 0 && t <= now && now - t < 1000 ? t : undefined;
}

/**
 * Times one gesture. Call `startInstant` where the gesture begins (the handler's first line) and `handlerDone` when the
 * handler has made the result; the sample is reported after the frame that draws it and the watch that follows. Cheap:
 * a clock read, two frame callbacks and one timeout.
 */
export function startInstant(
    surface: string,
    action: string,
    budget: InstantBudget,
    opts?: { extra?: () => Record<string, string | number>; quiet?: boolean; pressedAt?: number; clock?: InstantClock }
): { handlerDone: () => void } {
    const clock = opts?.clock ?? realClock;
    const began = clock.now();
    const pressedAt = opts?.pressedAt ?? currentEventTime(began) ?? began;
    let done = false;
    return {
        handlerDone: () => {
            if (done || (!opts?.clock && typeof requestAnimationFrame === "undefined")) return;
            done = true;
            const handlerEnd = clock.now();
            clock.raf(() => {
                const frameStart = clock.now();
                clock.raf(() => {
                    const painted = clock.now();
                    let last = painted;
                    let worst = 0;
                    const watch = (): void => {
                        const t = clock.now();
                        worst = Math.max(worst, t - last);
                        last = t;
                        if (t - painted < INSTANT_WATCH_MS) clock.raf(watch);
                        else
                            reportInstant(
                                {
                                    surface,
                                    action,
                                    ms: painted - pressedAt,
                                    inputDelayMs: began - pressedAt,
                                    handlerMs: handlerEnd - began,
                                    worstFrameMs: worst,
                                    extra: opts?.extra?.(),
                                    toFrameMs: frameStart - handlerEnd,
                                    frameMs: painted - frameStart,
                                },
                                budget,
                                { quiet: opts?.quiet }
                            );
                    };
                    clock.raf(watch);
                });
            });
        },
    };
}

if (typeof window !== "undefined") (window as unknown as { __instantTrace?: () => readonly InstantSample[] }).__instantTrace = instantTrace;
