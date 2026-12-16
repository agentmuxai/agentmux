// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How long a theme click takes from the press to the frame that shows the new colours, and what the JS settle cost
 * after it: one line per settled click (docs/specs/SPEC_INSTANT_THEME_SWITCH_2026_12_10.md §6).
 *
 *   [perf] theme click-to-paint theme=omarchy-nord ms=42 input-delay-ms=3 apply-ms=1 settle-ms=180 settle-task-ms=120 forced-layout-ms=0 panes=6
 *
 * `ms` is from the click's own timestamp to the start of the frame after the one that drew the new theme (the first
 * frame draws it, the frame after starts once it is on screen — the same convention as the palette and control lines).
 * `input-delay-ms` is how long the press waited before the handler began, `apply-ms` the handler's own work (the
 * attribute writes), `settle-ms` the press to the JS theme settled after that paint, `settle-task-ms` that settle
 * task itself, `forced-layout-ms` the forced style/layout the browser reported for the frames from the press to the
 * paint (Long Animation Frames; `n/a` where the runtime does not report them), and `panes` the displayed tab's panes.
 *
 * It observes and changes nothing: the click's handler runs as before, in its own task. A line is `console.info` at or
 * under the budget and `console.warn` over it, and the last 50 are kept as `__themeTrace()`.
 */

import { subscribeLongFrames, type LongFrame } from "./long-frames";

export const THEME_TRACE_MAX = 50;
/** Press to the frame that shows the new colours, in ms: over it the line is a warning. */
export const THEME_FIRST_PAINT_MS = 100;
/** A click whose frames did not come within this long (a hidden or frozen window) is not recorded. */
export const THEME_GIVE_UP_MS = 5000;

/** One completed theme click, as its line says it. */
export interface ThemeLine {
    theme: string;
    /** The press to the start of the frame after the one that drew the new colours. */
    ms: number;
    /** The press to the start of the handler: the page was busy when it came. */
    inputDelayMs: number;
    /** The handler's own run (phase A: the attribute writes). */
    applyMs: number;
    /** The press to the end of the JS settle that followed the paint (phase B). */
    settleMs: number;
    /** Phase B's own run: the JS theme flush. */
    settleTaskMs: number;
    /** Forced style/layout of the frames from the press to the paint, or null where long frames are not reported. */
    forcedLayoutMs: number | null;
    /** The displayed tab's panes at the time of the click. */
    panes: number;
    over: boolean;
    text: string;
}

/** One click in flight. Phase A, the paint, and phase B are reported as they happen. */
export interface ThemeTiming {
    /** Phase A is done: `applyMs` is its own run. Starts waiting for the frame that shows the result. */
    applied(applyMs: number): void;
    /** Phase B (the JS settle) starts. */
    settleStarted(): void;
    /** Phase B's flush is done: `settleTaskMs` is its own run. This finishes and logs the line. */
    settled(settleTaskMs: number): void;
    /** The theme was superseded by a later click, or the window went away: no line. */
    cancel(): void;
}

const RING_SIZE = 50;
const ring: ThemeLine[] = [];

/** The last 50 samples, newest last. Also at `window.__themeTrace()`. */
export function themeTrace(): readonly ThemeLine[] {
    return ring.slice();
}

/** The timestamp of the event being dispatched, when there is one and it is recent. */
function eventTime(now: number): number | undefined {
    const ev = typeof window !== "undefined" ? (window as unknown as { event?: Event }).event : undefined;
    const t = ev?.timeStamp;
    return typeof t === "number" && t > 0 && t <= now && now - t < 1000 ? t : undefined;
}

function longFramesReported(): boolean {
    if (typeof PerformanceObserver === "undefined") return false;
    const supported = (PerformanceObserver as unknown as { supportedEntryTypes?: string[] }).supportedEntryTypes;
    return !!supported?.includes("long-animation-frame");
}

function safePanes(panes: () => number): number {
    try {
        return panes();
    } catch {
        return 0;
    }
}

/** One click being timed: the press, the phases as they report, and the frames the paint is read from. */
interface ClickRun {
    theme: string;
    panes: () => number;
    pressedAt: number;
    began: number;
    reports: boolean;
    frames: LongFrame[];
    unsubscribe: () => void;
    applyMs: number;
    settleStart: number;
    settleTaskMs: number;
    painted: number;
    settledAt: number;
    settleDone: boolean;
    finished: boolean;
    giveUp?: ReturnType<typeof setTimeout>;
}

function stopWatching(run: ClickRun): void {
    run.unsubscribe();
    if (run.giveUp !== undefined) clearTimeout(run.giveUp);
    run.giveUp = undefined;
}

/** How much of [start, end] falls inside [from, to]; 0 when they do not overlap. */
function overlap(start: number, end: number, from: number, to: number): number {
    return Math.max(0, Math.min(end, to) - Math.max(start, from));
}

/**
 * The forced style/layout the browser reported for the frames overlapping the press-to-paint interval, in ms.
 * A frame that began before the press (a long animation frame already running when the click landed) still
 * counts, but only its script work inside [pressedAt, painted]: the script timings clip each script's forced
 * layout to its share inside the interval (a script with no start time falls back to the frame's overlap).
 */
function forcedLayoutOf(run: ClickRun): number {
    const from = run.pressedAt;
    const to = run.painted;
    let forced = 0;
    for (const f of run.frames) {
        const frameStart = f.startTime;
        const frameEnd = frameStart + f.duration;
        const frameInside = overlap(frameStart, frameEnd, from, to);
        if (frameInside <= 0) continue;
        const frameAllInside = frameStart >= from && frameEnd <= to;
        for (const s of f.scripts ?? []) {
            const amount = s.forcedStyleAndLayoutDuration ?? 0;
            if (amount <= 0) continue;
            if (frameAllInside) {
                forced += amount;
                continue;
            }
            const scriptStart = s.startTime ?? frameStart;
            const scriptEnd = s.startTime == null ? frameEnd : Math.min(frameEnd, scriptStart + s.duration);
            const scriptInside = overlap(scriptStart, scriptEnd, from, to);
            if (scriptInside <= 0) continue;
            const scriptSpan = scriptEnd - scriptStart;
            const share = scriptSpan > 0 ? scriptInside / scriptSpan : frameInside / Math.max(f.duration, 1);
            forced += amount * Math.min(1, share);
        }
    }
    return forced;
}

/** Builds and logs the line, once both the paint and the settle are known. */
function publish(run: ClickRun): void {
    const ms = run.painted - run.pressedAt;
    const over = ms > THEME_FIRST_PAINT_MS;
    const r = (n: number) => Math.round(Math.max(0, n));
    const count = safePanes(run.panes);
    const text =
        `[perf] theme click-to-paint theme=${run.theme} ms=${r(ms)} input-delay-ms=${r(run.began - run.pressedAt)} apply-ms=${r(run.applyMs)} ` +
        `settle-ms=${r(run.settledAt - run.pressedAt)} settle-task-ms=${r(run.settleTaskMs)} ` +
        `forced-layout-ms=${run.reports ? r(forcedLayoutOf(run)) : "n/a"} panes=${count}`;
    ring.push({
        theme: run.theme,
        ms,
        inputDelayMs: run.began - run.pressedAt,
        applyMs: run.applyMs,
        settleMs: run.settledAt - run.pressedAt,
        settleTaskMs: run.settleTaskMs,
        forcedLayoutMs: run.reports ? forcedLayoutOf(run) : null,
        panes: count,
        over,
        text,
    });
    if (ring.length > RING_SIZE) ring.shift();
    (over ? console.warn : console.info)(text);
}

function finish(run: ClickRun): void {
    if (run.finished || run.painted === 0 || !run.settleDone) return;
    run.finished = true;
    stopWatching(run);
    publish(run);
}

/** Waits for the frame after the next one: the next draws the new theme, the one after starts once it is on screen. */
function readPaint(run: ClickRun): void {
    if (typeof requestAnimationFrame === "undefined") {
        run.painted = performance.now();
        finish(run);
        return;
    }
    requestAnimationFrame(() => {
        requestAnimationFrame((t) => {
            run.painted = typeof t === "number" && t > 0 ? t : performance.now();
            finish(run);
        });
    });
}

/**
 * Times one theme click. Call where the gesture begins (the handler's first line), then `applied` once the theme's
 * attributes are on the document, `settleStarted`/`settled` around the JS theme flush that follows the paint.
 */
export function beginThemeClick(theme: string, panes: () => number): ThemeTiming {
    const now = () => performance.now();
    const began = now();
    const reports = longFramesReported();
    const run: ClickRun = {
        theme,
        panes,
        pressedAt: eventTime(began) ?? began,
        began,
        reports,
        frames: [],
        unsubscribe: () => {},
        applyMs: 0,
        settleStart: 0,
        settleTaskMs: 0,
        painted: 0,
        settledAt: 0,
        settleDone: false,
        finished: false,
    };
    if (reports) run.unsubscribe = subscribeLongFrames((f) => run.frames.push(f));

    return {
        applied: (ms) => {
            if (run.finished) return;
            run.applyMs = ms;
            readPaint(run);
            run.giveUp ??= setTimeout(() => {
                if (run.finished) return;
                run.finished = true;
                stopWatching(run);
            }, THEME_GIVE_UP_MS);
        },
        settleStarted: () => {
            if (run.finished) return;
            run.settleStart = now();
        },
        settled: (taskMs) => {
            if (run.finished) return;
            run.settleDone = true;
            run.settleTaskMs = taskMs;
            run.settledAt = run.settleStart + taskMs;
            finish(run);
        },
        cancel: () => {
            if (run.finished) return;
            run.finished = true;
            stopWatching(run);
        },
    };
}

if (typeof window !== "undefined") (window as unknown as { __themeTrace?: () => readonly ThemeLine[] }).__themeTrace = themeTrace;
