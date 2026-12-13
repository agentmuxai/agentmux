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

/**
 * Times one theme click. Call where the gesture begins (the handler's first line), then `applied` once the theme's
 * attributes are on the document, `settleStarted`/`settled` around the JS theme flush that follows the paint.
 */
export function beginThemeClick(theme: string, panes: () => number): ThemeTiming {
    const now = () => performance.now();
    const began = now();
    const pressedAt = eventTime(began) ?? began;
    const reports = longFramesReported();
    const frames: LongFrame[] = [];
    const unsubscribe = reports ? subscribeLongFrames((f) => frames.push(f)) : () => {};

    let applyMs = 0;
    let settleStart = 0;
    let settleTaskMs = 0;
    let painted = 0;
    let settledAt = 0;
    let settleDone = false;
    let finished = false;
    let giveUp: ReturnType<typeof setTimeout> | undefined;

    const cleanup = (): void => {
        unsubscribe();
        if (giveUp !== undefined) clearTimeout(giveUp);
        giveUp = undefined;
    };

    const finish = (): void => {
        if (finished || painted === 0 || !settleDone) return;
        finished = true;
        cleanup();
        const ms = painted - pressedAt;
        let forced = 0;
        if (reports) {
            for (const f of frames) {
                if (f.startTime >= pressedAt && f.startTime <= painted) {
                    for (const s of f.scripts ?? []) forced += s.forcedStyleAndLayoutDuration ?? 0;
                }
            }
        }
        const over = ms > THEME_FIRST_PAINT_MS;
        const r = (n: number) => Math.round(Math.max(0, n));
        const count = safePanes(panes);
        const text =
            `[perf] theme click-to-paint theme=${theme} ms=${r(ms)} input-delay-ms=${r(began - pressedAt)} apply-ms=${r(applyMs)} ` +
            `settle-ms=${r(settledAt - pressedAt)} settle-task-ms=${r(settleTaskMs)} ` +
            `forced-layout-ms=${reports ? r(forced) : "n/a"} panes=${count}`;
        ring.push({
            theme,
            ms,
            inputDelayMs: began - pressedAt,
            applyMs,
            settleMs: settledAt - pressedAt,
            settleTaskMs,
            forcedLayoutMs: reports ? forced : null,
            panes: count,
            over,
            text,
        });
        if (ring.length > RING_SIZE) ring.shift();
        (over ? console.warn : console.info)(text);
    };

    // The frame after the next one starts once the frame that drew the new theme is on screen.
    const readPaint = (): void => {
        if (typeof requestAnimationFrame === "undefined") {
            painted = now();
            finish();
            return;
        }
        requestAnimationFrame(() => {
            requestAnimationFrame((t) => {
                painted = typeof t === "number" && t > 0 ? t : now();
                finish();
            });
        });
    };

    return {
        applied: (ms) => {
            if (finished) return;
            applyMs = ms;
            readPaint();
            giveUp ??= setTimeout(() => {
                if (finished) return;
                finished = true;
                cleanup();
            }, THEME_GIVE_UP_MS);
        },
        settleStarted: () => {
            if (finished) return;
            settleStart = now();
        },
        settled: (taskMs) => {
            if (finished) return;
            settleDone = true;
            settleTaskMs = taskMs;
            settledAt = settleStart + taskMs;
            finish();
        },
        cancel: () => {
            if (finished) return;
            finished = true;
            cleanup();
        },
    };
}

if (typeof window !== "undefined") (window as unknown as { __themeTrace?: () => readonly ThemeLine[] }).__themeTrace = themeTrace;
