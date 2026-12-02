// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Long Animation Frames (Chromium 123+) in the page log.
 *
 * The long-task line (`observers.ts`) says that a task took N ms, and nothing about what ran. A frame
 * of 50 ms or more, from the Long Animation Frames API, also says which scripts ran in it, who invoked
 * them (a websocket message handler, a timer, a rAF callback) from which file and function, and how
 * much of the frame was rendering and style/layout. One `[perf] long-frame` line per frame answers
 * "what filled it" from the log alone, where before it took a lab run with a probe.
 *
 * Lines are rate limited: a window that is janky for a minute would otherwise write a line per frame
 * and make the log pipe part of the problem; the frames not described are counted in the next line.
 */

const PERF_LOG_PREFIX = "[perf]";
/** At most this many frames are described in each `WINDOW_MS`. */
const MAX_LINES = 5;
const WINDOW_MS = 1000;
/** The scripts named in a line, the slowest first. */
const TOP_SCRIPTS = 3;
/** A frame's time outside its scripts and its rendering is put on its line from this many ms. */
const OTHER_WORTH_NAMING_MS = 5;

/** The parts of a `PerformanceLongAnimationFrameTiming` entry the line uses. */
export interface LongFrame {
    startTime: number;
    duration: number;
    blockingDuration?: number;
    renderStart?: number;
    styleAndLayoutStart?: number;
    scripts?: LongFrameScript[];
}

/** The parts of a `PerformanceScriptTiming` entry the line uses. */
export interface LongFrameScript {
    /** When the script was entered (page clock, ms); absent on a runtime that does not say. */
    startTime?: number;
    duration: number;
    invoker?: string;
    invokerType?: string;
    sourceURL?: string;
    sourceFunctionName?: string;
    sourceCharPosition?: number;
    forcedStyleAndLayoutDuration?: number;
}

const ms = (n: number): string => `${Math.round(n)}ms`;
const fileOf = (url: string): string => url.split(/[?#]/)[0].split("/").pop() ?? "";

export function describeScript(s: LongFrameScript): string {
    const who = [s.invokerType, s.invoker].filter(Boolean).join(" ");
    const where = s.sourceURL
        ? ` @ ${fileOf(s.sourceURL)}${s.sourceCharPosition != null && s.sourceCharPosition >= 0 ? `:${s.sourceCharPosition}` : ""}`
        : "";
    const fn = s.sourceFunctionName ? ` ${s.sourceFunctionName}` : "";
    const forced = s.forcedStyleAndLayoutDuration ? ` (forced layout ${ms(s.forcedStyleAndLayoutDuration)})` : "";
    return `${ms(s.duration)} ${who}${fn}${where}${forced}`.replace(/\s+/g, " ").trim();
}

/**
 * Where a long frame's time went, in ms. `script` is every script the frame lists. `render` is the rendering steps
 * without the scripts that ran inside them (frame callbacks, observers). `other` is what is left before rendering began:
 * the page's thread was held by work that is not this page's script (the engine collecting garbage, the browser's own
 * work, another frame's script), or it was free and the frame was simply produced late. A script that does not say when
 * it began is taken to have run before rendering.
 */
export interface FrameSplit {
    script: number;
    render: number;
    other: number;
}
export function splitFrame(frame: LongFrame): FrameSplit {
    const end = frame.startTime + frame.duration;
    const renderStart = frame.renderStart ? Math.min(end, Math.max(frame.startTime, frame.renderStart)) : end;
    let script = 0;
    let inRender = 0;
    for (const s of frame.scripts ?? []) {
        script += s.duration;
        if (s.startTime != null && s.startTime >= renderStart) inRender += s.duration;
    }
    const renderSpan = end - renderStart;
    return {
        script,
        render: Math.max(0, renderSpan - inRender),
        other: Math.max(0, frame.duration - renderSpan - (script - inRender)),
    };
}

/**
 * Whether one of the frame's tasks ran 50 ms or more. A positive `blockingDuration` alone does not say so: the browser
 * adds the frame's rendering time to its longest task before taking the 50 ms off, so four tasks of 20 ms and 40 ms of
 * rendering give 10 with no long task among them. With a task of 50 ms or more the figure is at least the rendering
 * time (that task's excess is not negative, and the rendering time is added on top); with none it is below it.
 */
export function hadLongTask(frame: LongFrame): boolean {
    const blocking = frame.blockingDuration ?? 0;
    if (blocking <= 0) return false;
    const end = frame.startTime + frame.duration;
    const renderStart = frame.renderStart ? Math.min(end, Math.max(frame.startTime, frame.renderStart)) : end;
    return blocking >= end - renderStart;
}

/** Why a frame was long, in a word: the classes the typing probe counts its stalls by. */
export type FrameCause = "forced-layout" | "ws-message" | "frame-callback" | "script" | "render" | "other-task" | "late-frame";

/**
 * The class of a long frame, by where most of its time went (`splitFrame`), so that a small script in a frame that was
 * mostly something else does not name it:
 * - `other-task`: mostly time that is neither a listed script nor rendering, with a long task in it (`hadLongTask`): the
 *   thread was busy with something the page's script did not do. `late-frame`: the same with no long task: the frame
 *   came late, the thread free or in tasks too short to be listed.
 * - `render`: rendering took longer than the scripts, or there were none.
 * - otherwise the scripts. Forced layout: at least half of their time was the browser laying the page out for a read.
 *   Else by what invoked the slowest one: a websocket message, a frame callback, or any other script.
 */
export function classifyFrame(frame: LongFrame): FrameCause {
    const split = splitFrame(frame);
    if (split.other > split.script && split.other > split.render) return hadLongTask(frame) ? "other-task" : "late-frame";
    const scripts = frame.scripts ?? [];
    if (scripts.length === 0 || split.render > split.script) return "render";
    const total = scripts.reduce((sum, s) => sum + s.duration, 0);
    const forced = scripts.reduce((sum, s) => sum + (s.forcedStyleAndLayoutDuration ?? 0), 0);
    if (total > 0 && forced * 2 >= total) return "forced-layout";
    const top = scripts.reduce((a, b) => (b.duration > a.duration ? b : a));
    const who = `${top.invokerType ?? ""} ${top.invoker ?? ""}`;
    if (/onmessage/i.test(who)) return "ws-message";
    if (/FrameRequestCallback/.test(who)) return "frame-callback";
    return "script";
}

/** Who hears of each long frame, before the log's rate limit (the typing probe matches its stalls to them). */
const frameListeners = new Set<(frame: LongFrame) => void>();
export function subscribeLongFrames(listener: (frame: LongFrame) => void): () => void {
    frameListeners.add(listener);
    return () => void frameListeners.delete(listener);
}

/**
 * Whether the page was in view when the line is written: a frame that is long while the window is hidden or not
 * focused is not a frame a person waited for. Empty when it was visible and focused (and under node).
 */
export function pageState(): string {
    if (typeof document === "undefined") return "";
    if (document.visibilityState !== "visible") return " [page hidden]";
    return document.hasFocus() ? "" : " [window not focused]";
}

/** One line for a long frame: its length, how it divides, and the slowest scripts in it. */
export function describeLongFrame(frame: LongFrame): string {
    const end = frame.startTime + frame.duration;
    const scripts = [...(frame.scripts ?? [])].sort((a, b) => b.duration - a.duration);
    const parts = [`scripts ${ms(scripts.reduce((sum, s) => sum + s.duration, 0))}`];
    if (frame.renderStart) parts.push(`render ${ms(end - frame.renderStart)}`);
    if (frame.styleAndLayoutStart) parts.push(`style+layout ${ms(end - frame.styleAndLayoutStart)}`);
    // What is neither a listed script nor rendering, when it is worth a word (splitFrame).
    const other = splitFrame(frame).other;
    if (other >= OTHER_WORTH_NAMING_MS) parts.push(`other ${ms(other)}`);
    const blocking = frame.blockingDuration ? ` (blocking ${ms(frame.blockingDuration)})` : "";
    const top = scripts.slice(0, TOP_SCRIPTS).map(describeScript);
    const more = scripts.length > TOP_SCRIPTS ? `; +${scripts.length - TOP_SCRIPTS} more` : "";
    return `long-frame ${ms(frame.duration)}${blocking}: ${parts.join(", ")}${top.length ? `; ${top.join("; ")}${more}` : "; no script"}`;
}

/** Logs a frame's line, up to `MAX_LINES` per `WINDOW_MS`; the frames over that are counted into the next line. */
export function createLongFrameLogger(
    log: (line: string) => void,
    now: () => number = () => performance.now(),
): (frame: LongFrame) => void {
    let windowStart = -Infinity;
    let inWindow = 0;
    let skipped = 0;
    return (frame) => {
        const t = now();
        if (t - windowStart >= WINDOW_MS) {
            windowStart = t;
            inWindow = 0;
        }
        if (inWindow >= MAX_LINES) {
            skipped++;
            return;
        }
        inWindow++;
        const dropped = skipped ? ` (+${skipped} long frames not logged)` : "";
        skipped = 0;
        log(`${PERF_LOG_PREFIX} ${describeLongFrame(frame)}${pageState()}${dropped}`);
    };
}

/** Starts the observer when the runtime has Long Animation Frames; null when it doesn't. */
export function startLongFrameObserver(): (() => void) | null {
    if (typeof PerformanceObserver === "undefined") return null;
    const supported = (PerformanceObserver as unknown as { supportedEntryTypes?: string[] }).supportedEntryTypes;
    if (!supported?.includes("long-animation-frame")) return null;
    const logFrame = createLongFrameLogger((line) => console.warn(line));
    const observer = new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
            const frame = entry as unknown as LongFrame;
            for (const listener of frameListeners) listener(frame);
            logFrame(frame);
        }
    });
    try {
        observer.observe({ type: "long-animation-frame", buffered: true });
    } catch (e) {
        console.warn(`${PERF_LOG_PREFIX} long-animation-frame observer failed to attach:`, e);
        return null;
    }
    return () => observer.disconnect();
}
