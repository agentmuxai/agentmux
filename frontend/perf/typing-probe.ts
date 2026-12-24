// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Key to painted frame, per surface: the one measure of typing that was missing.
 *
 * `slow-interaction` lines carry only the keys over a threshold, and the composer's own marks end before the paint, so
 * nothing could say how typing felt on the whole, or whether a change made it better. This probe times every typing
 * key (a character, Backspace or Delete, in a text field of any surface) from the event's time stamp to the end of the
 * next rendering opportunity: one frame callback, then a message task, which runs after that frame's style, layout and
 * paint have been produced. That is a proxy for "on screen" (it does not see the compositor or the display), and it
 * includes the input delay (the thread busy before the handler) and the presentation (the frame after it): the two
 * parts the handler's own time leaves out.
 *
 * Once a minute it writes one `[perf] typing key-to-paint` line per surface that had keys: how many, the median, the
 * 95th and 99th percentile and the worst, the stalls of 100 ms and 250 ms or more, and what the stalls were (the class
 * of the long frame they overlapped, by where most of that frame's time went: forced layout, a websocket message, a
 * frame callback or other script; rendering; a long task that was not the page's script (`other-task`) or a frame that
 * came late with no such task (`late-frame`); or unknown when no long frame matched, which is a defect to chase). Never
 * which key, never what was typed. The line also says what the probe itself cost per key.
 */

import { census } from "./census";
import { flightRecorder } from "./flight-recorder";
import { classifyFrame, subscribeLongFrames, type FrameCause, type LongFrame } from "./long-frames";

const PERF_LOG_PREFIX = "[perf]";
export const WINDOW_MS = 60_000;
/** A key to paint at or over this is a stall; at or over the hard one it is a freeze. */
const STALL_MS = 100;
const FREEZE_MS = 250;
/** The 99th percentile a surface should stay under (the front door's budget); a window over it is marked. */
export const BUDGET_P99_MS = 32;
/** Bounds, so a long burst of keys or a very janky minute does not grow what the probe holds. */
const MAX_SAMPLES = 4096;
const MAX_STALLS = 200;
const RECENT_FRAMES = 512;

/** Where the person is typing. */
type Surface = "composer" | "terminal" | "editor" | "palette" | "address-bar" | "input" | "text";
type StallCause = FrameCause | "unknown";

const TEXT_INPUT_TYPES = new Set(["", "text", "search", "url", "email", "tel", "password", "number"]);

/** The surface a key's target belongs to, or null when it is not a text field. Reads no layout. */
export function surfaceOf(target: EventTarget | null): Surface | null {
    if (typeof Element === "undefined" || !(target instanceof Element)) return null;
    if (target.closest(".xterm")) return "terminal";
    if (target.closest(".cm-editor")) return "editor";
    if (target.classList.contains("agent-input")) return "composer";
    if (target.classList.contains("command-palette-input")) return "palette";
    if (target.classList.contains("browser-address-bar")) return "address-bar";
    if (target.tagName === "TEXTAREA") return "input";
    if (target.tagName === "INPUT" && TEXT_INPUT_TYPES.has((target as HTMLInputElement).type)) return "input";
    if (target.closest('[contenteditable]:not([contenteditable="false"])')) return "text";
    return null;
}

/** A key that puts a character in a field or takes one out. Enter, arrows, shortcuts and IME composition are not. */
export function isTypingKey(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "altKey" | "isComposing">): boolean {
    if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return false;
    return e.key.length === 1 || e.key === "Backspace" || e.key === "Delete";
}

/** The value at the given percentile (nearest rank) of an ascending list. */
export function percentile(sorted: readonly number[], p: number): number {
    if (sorted.length === 0) return 0;
    return sorted[Math.min(sorted.length - 1, Math.max(0, Math.ceil((p / 100) * sorted.length) - 1))];
}

interface Stall {
    surface: Surface;
    start: number;
    end: number;
}

interface Bucket {
    samples: number[];
    keys: number;
    stalls: number;
    freezes: number;
    worst: number;
}

/** The class of the long frame a stall overlapped the most; `unknown` when none overlapped (a defect to chase). */
function causeOf(s: Stall, frames: readonly { start: number; end: number; cause: FrameCause }[]): StallCause {
    let best: StallCause = "unknown";
    let bestOverlap = 0;
    for (const f of frames) {
        const overlap = Math.min(f.end, s.end) - Math.max(f.start, s.start);
        if (overlap > bestOverlap) {
            bestOverlap = overlap;
            best = f.cause;
        }
    }
    return best;
}

/** The stalls of a window by surface and the class of the long frame each overlapped. */
function stallCauses(stalls: readonly Stall[], frames: readonly { start: number; end: number; cause: FrameCause }[]): Map<Surface, Map<StallCause, number>> {
    const causes = new Map<Surface, Map<StallCause, number>>();
    for (const s of stalls) {
        const m = causes.get(s.surface) ?? new Map<StallCause, number>();
        const c = causeOf(s, frames);
        m.set(c, (m.get(c) ?? 0) + 1);
        causes.set(s.surface, m);
    }
    return causes;
}

/** One surface's window as numbers (what the line says, and what an attached agent reads: frontend/perf/attach.ts). */
export interface TypingSurfaceStats {
    surface: string;
    keys: number;
    median_ms: number;
    p95_ms: number;
    p99_ms: number;
    worst_ms: number;
    stalls_100ms: number;
    stalls_250ms: number;
    /** Stalls by the class of the long frame they overlapped. */
    stall_causes: Record<string, number>;
}

function statsOf(surface: Surface, b: Bucket, causes: ReadonlyMap<StallCause, number> | undefined): TypingSurfaceStats {
    const sorted = [...b.samples].sort((x, y) => x - y);
    return {
        surface,
        keys: b.keys,
        median_ms: Math.round(percentile(sorted, 50)),
        p95_ms: Math.round(percentile(sorted, 95)),
        p99_ms: Math.round(percentile(sorted, 99)),
        worst_ms: Math.round(b.worst),
        stalls_100ms: b.stalls,
        stalls_250ms: b.freezes,
        stall_causes: Object.fromEntries(causes ?? []),
    };
}

/** The line for one surface's minute: its keys, how they were distributed, its stalls and what they were. */
function describeWindow(surface: Surface, b: Bucket, causes: ReadonlyMap<StallCause, number> | undefined, perKeyCostMs: number): string {
    const st = statsOf(surface, b, causes);
    const why = [...(causes ?? [])].sort((x, y) => y[1] - x[1]).map(([c, n]) => `${c}:${n}`).join(",");
    const over = st.p99_ms > BUDGET_P99_MS || b.freezes > 0 ? " OVER-BUDGET" : "";
    return (
        `${PERF_LOG_PREFIX} typing key-to-paint window=${Math.round(WINDOW_MS / 1000)}s surface=${surface} keys=${b.keys} ` +
        `median=${st.median_ms}ms p95=${st.p95_ms}ms p99=${st.p99_ms}ms ` +
        `worst=${st.worst_ms}ms stalls100=${b.stalls} stalls250=${b.freezes}${why ? ` causes=${why}` : ""} ` +
        `probe=${perKeyCostMs.toFixed(3)}ms/key${over}`
    );
}

interface TypingProbe {
    /** A typing key was pressed on `surface` at `startTime` (the event's time stamp). */
    key(surface: Surface, startTime: number): void;
    /** A long frame was seen (so a stall can be matched to what filled it). */
    frame(frame: LongFrame): void;
    /** Writes the lines for the window so far and starts a new one. */
    flush(): void;
    /** Adds time the caller spent in the probe's own code (its handler), for the cost per key. */
    addCost(ms: number): void;
    /** The window so far and the last whole one, as numbers; changes nothing (an attached agent reads it). */
    peek(): TypingPeek;
}

/** What `peek` answers: the window in progress, and the one before it (empty until the first minute has passed). */
export interface TypingPeek {
    current: TypingSurfaceStats[];
    /** How long the window in progress has run. */
    current_ms: number;
    previous: TypingSurfaceStats[];
    /** The probe's own cost per key in the window in progress. */
    probe_ms_per_key: number;
    /** How long since the last typing key (any window), or null when none was pressed since the page loaded. A profile reads it to stay out of the person's way. */
    since_last_key_ms: number | null;
}

/**
 * The probe without the page: `nextPaint(atFrame, afterPaint)` calls `atFrame` inside the next frame's callback and
 * `afterPaint` after that frame's rendering (a key pressed between the two belongs to the frame after), `now` is the clock
 * the key times come from, `log` receives each whole line, `[perf]` prefix included.
 */
export function createTypingProbe(opts: { log: (line: string) => void; now?: () => number; nextPaint: (atFrame: () => void, afterPaint: () => void) => void }): TypingProbe {
    const now = opts.now ?? (() => performance.now());
    let pending: { surface: Surface; startTime: number }[] = [];
    let scheduled = false;
    // The keys each frame callback took, waiting for that frame's rendering to end.
    const sealed: { surface: Surface; startTime: number }[][] = [];
    let buckets = new Map<Surface, Bucket>();
    let stalls: Stall[] = [];
    let cost = 0;
    let keys = 0;
    let lastKeyAt: number | null = null;
    let windowStart = now();
    let previous: TypingSurfaceStats[] = [];
    const frames: { start: number; end: number; cause: FrameCause }[] = [];

    const bucketOf = (surface: Surface): Bucket => {
        let b = buckets.get(surface);
        if (!b) buckets.set(surface, (b = { samples: [], keys: 0, stalls: 0, freezes: 0, worst: 0 }));
        return b;
    };

    // One frame callback and one message per frame serve every key pressed since the last: a held key is not one
    // callback per repeat. The frame callback takes the keys pressed so far; one pressed after it asks for the next frame.
    const seal = (): void => {
        scheduled = false;
        sealed.push(pending);
        pending = [];
    };
    const drain = (): void => {
        const end = now();
        const batch = sealed.shift() ?? [];
        for (const k of batch) {
            const ms = Math.max(0, end - k.startTime);
            const b = bucketOf(k.surface);
            flightRecorder()?.key(k.surface, ms);
            b.keys++;
            if (b.samples.length < MAX_SAMPLES) b.samples.push(ms);
            b.worst = Math.max(b.worst, ms);
            if (ms >= STALL_MS) {
                b.stalls++;
                if (stalls.length < MAX_STALLS) stalls.push({ surface: k.surface, start: k.startTime, end });
            }
            if (ms >= FREEZE_MS) b.freezes++;
        }
        cost += now() - end;
    };

    const causesBySurface = (): Map<Surface, Map<StallCause, number>> => stallCauses(stalls, frames);

    return {
        peek() {
            const causes = causesBySurface();
            const current = [...buckets].map(([surface, b]) => statsOf(surface, b, causes.get(surface)));
            return {
                current,
                current_ms: Math.round(now() - windowStart),
                previous,
                probe_ms_per_key: keys > 0 ? cost / keys : 0,
                since_last_key_ms: lastKeyAt === null ? null : Math.max(0, Math.round(now() - lastKeyAt)),
            };
        },
        key(surface, startTime) {
            keys++;
            lastKeyAt = now();
            census()?.key();
            pending.push({ surface, startTime });
            if (!scheduled) {
                scheduled = true;
                opts.nextPaint(seal, drain);
            }
        },
        frame(frame) {
            frames.push({ start: frame.startTime, end: frame.startTime + frame.duration, cause: classifyFrame(frame) });
            if (frames.length > RECENT_FRAMES) frames.shift();
        },
        addCost(ms) {
            cost += ms;
        },
        flush() {
            // The causes are matched now, not when the key finished: a long frame's entry reaches the page a little
            // after the frame, so at flush time the minute's frames are all known.
            const causes = causesBySurface();
            const perKey = keys > 0 ? cost / keys : 0;
            previous = [...buckets].map(([surface, b]) => statsOf(surface, b, causes.get(surface)));
            for (const [surface, b] of buckets) opts.log(describeWindow(surface, b, causes.get(surface), perKey));
            windowStart = now();
            buckets = new Map();
            stalls = [];
            cost = 0;
            keys = 0;
        },
    };
}

let active: TypingProbe | null = null;
/** The page's typing probe, or null before it starts (and under node). */
export function typingProbe(): TypingProbe | null {
    return active;
}

/** Starts the probe on the page: a capture keydown listener and a once-a-minute line. Returns how to stop it. */
export function startTypingProbe(): (() => void) | null {
    if (typeof document === "undefined" || typeof requestAnimationFrame !== "function" || typeof MessageChannel === "undefined") return null;
    // One channel for every key: the message is posted from inside a frame callback, so it runs after that frame's
    // rendering, not before it.
    const channel = new MessageChannel();
    const waiting: (() => void)[] = [];
    channel.port1.onmessage = () => {
        for (const cb of waiting.splice(0)) cb();
    };
    const probe = createTypingProbe({
        log: (line) => console.warn(line),
        nextPaint: (atFrame, afterPaint) => {
            requestAnimationFrame(() => {
                atFrame();
                waiting.push(afterPaint);
                channel.port2.postMessage(0);
            });
        },
    });
    const onKeyDown = (e: KeyboardEvent): void => {
        const began = performance.now();
        if (!isTypingKey(e)) return;
        const surface = surfaceOf(e.target);
        if (surface) probe.key(surface, e.timeStamp);
        probe.addCost(performance.now() - began);
    };
    document.addEventListener("keydown", onKeyDown, { capture: true, passive: true });
    const unsubscribe = subscribeLongFrames((f) => probe.frame(f));
    const timer = setInterval(() => probe.flush(), WINDOW_MS);
    active = probe;
    return () => {
        if (active === probe) active = null;
        document.removeEventListener("keydown", onKeyDown, { capture: true });
        unsubscribe();
        clearInterval(timer);
        channel.port1.close();
    };
}
