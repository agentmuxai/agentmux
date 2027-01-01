// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What an agent attached to this instance may read of the page (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md).
 *
 * `window.__agentmux_attach.snapshot()` returns the numbers the page's recorders already keep, in a fixed shape: frame
 * stalls, typing key-to-paint, the re-run census, interaction and IPC timings, and the size of the page. The host calls it
 * (crates/cef `browser_api/attach_bridge.rs`) for an agent that srv has given a lease; nothing a caller sends reaches the
 * page, and nothing in the answer is free text: every field is a count, a duration or a size, or a name from a short,
 * sanitised kind (an element class, a surface, a frame cause, a script's file and function name).
 *
 * Never in a snapshot: text, titles, ids, URLs, paths, attribute values, or the content of anything. The `tidy` rule below is
 * what holds the names to that, and a test plants markers in the page and checks none reaches the answer.
 */

import { readCollections } from "./attach-collections";
import { census, type CensusPeek } from "./census";
import { classifyFrame, splitFrame, subscribeLongFrames, type FrameCause, type LongFrame } from "./long-frames";
import { perfStore } from "./store";
import { typingProbe, type TypingPeek } from "./typing-probe";

export const ATTACH_SCHEMA = 1;

/** The groups a snapshot is made of. */
export const ATTACH_GROUPS = ["frames", "typing", "census", "ipc", "page"] as const;
export type AttachGroup = (typeof ATTACH_GROUPS)[number];

/** How long the frame record keeps a frame, and the most it holds. */
const FRAME_KEEP_MS = 5 * 60_000;
const FRAME_KEEP_MAX = 600;
/** The window of the frame summary, and the frames listed one by one. */
const FRAME_WINDOW_MS = 60_000;
const FRAMES_LISTED = 12;
const SCRIPTS_PER_FRAME = 3;
/** The IPC commands and interaction kinds listed. */
const IPC_LISTED = 15;
/** The longest name a snapshot carries. */
const NAME_MAX = 48;

/**
 * A name as a snapshot may carry it: the characters of an identifier, an element class or a file name, cut short. A
 * run of anything else (a space-separated phrase is not one; a quote, a slash, an equals sign or a bracket would be how
 * text or a path gets in) becomes `_`.
 */
export function tidy(name: unknown): string {
    const s = typeof name === "string" ? name : "";
    return s.slice(0, NAME_MAX).replace(/[^A-Za-z0-9_$.:#-]+/g, "_");
}

/** A name from the census: `group` and the kind of thing, which may be `tag.class` or `#text in tag.class` (single spaces kept). */
function tidyCensusName(name: string): string {
    return name
        .slice(0, NAME_MAX)
        .replace(/[^A-Za-z0-9_$.:# -]+/g, "_")
        .replace(/ {2,}/g, " ");
}

interface FrameRecord {
    at: number;
    duration: number;
    blocking: number;
    cause: FrameCause;
    scripts: number;
    render: number;
    other: number;
    top: { duration: number; invoker_type: string; fn: string; file: string }[];
}

const frames: FrameRecord[] = [];
/** The long-frame time the record has seen since it started (never trimmed): srv takes the difference of two looks to get a rate. */
let everMs = 0;
/** When the record began: before that the page kept nothing, so a minute that reaches back past it is shorter than a minute. */
let recordStart = 0;
let ringStop: (() => void) | null = null;

const fileOf = (url: string): string => url.split(/[?#]/)[0].split("/").pop() ?? "";

/** A long frame as the record keeps it: numbers, the cause class, and the slowest scripts by file and function name only. */
export function recordOf(frame: LongFrame): FrameRecord {
    const split = splitFrame(frame);
    const scripts = [...(frame.scripts ?? [])].sort((a, b) => b.duration - a.duration).slice(0, SCRIPTS_PER_FRAME);
    return {
        at: frame.startTime,
        duration: frame.duration,
        blocking: frame.blockingDuration ?? 0,
        cause: classifyFrame(frame),
        scripts: split.script,
        render: split.render,
        other: split.other,
        top: scripts.map((s) => ({
            duration: s.duration,
            invoker_type: tidy(s.invokerType),
            fn: tidy(s.sourceFunctionName),
            file: tidy(s.sourceURL ? fileOf(s.sourceURL) : ""),
        })),
    };
}

/** Keeps the long frames of the last minutes, so a snapshot can say what stalled lately, not only what stalls now. */
export function startFrameRecord(): (() => void) | null {
    if (ringStop) return ringStop;
    recordStart = typeof performance !== "undefined" ? performance.now() : 0;
    const unsubscribe = subscribeLongFrames((frame) => {
        frames.push(recordOf(frame));
        everMs += frame.duration;
        const cutoff = frame.startTime - FRAME_KEEP_MS;
        while (frames.length > FRAME_KEEP_MAX || (frames.length > 0 && frames[0].at < cutoff)) frames.shift();
    });
    ringStop = () => {
        unsubscribe();
        frames.length = 0;
        everMs = 0;
        ringStop = null;
    };
    return ringStop;
}

const r1 = (n: number): number => Math.round(n * 10) / 10;

/** The frames group: the last minute's long frames in total and by cause, and the latest ones one by one. */
export function framesGroup(now: number, list: readonly FrameRecord[] = frames) {
    const recent = list.filter((f) => f.at >= now - FRAME_WINDOW_MS);
    // The time the list really covers: not the whole minute when the record began later, or when it is full and has dropped older frames.
    const from = Math.max(now - FRAME_WINDOW_MS, recordStart, list.length >= FRAME_KEEP_MAX ? list[0].at : 0);
    const covered = Math.max(1000, Math.min(FRAME_WINDOW_MS, Math.round(now - from)));
    const by_cause: Record<string, number> = {};
    for (const f of recent) by_cause[f.cause] = (by_cause[f.cause] ?? 0) + 1;
    return {
        window_ms: covered,
        ever_ms: r1(everMs),
        count: recent.length,
        total_ms: r1(recent.reduce((sum, f) => sum + f.duration, 0)),
        worst_ms: r1(recent.reduce((m, f) => Math.max(m, f.duration), 0)),
        by_cause,
        latest: recent.slice(-FRAMES_LISTED).map((f) => ({
            ago_ms: Math.round(now - f.at),
            duration_ms: r1(f.duration),
            blocking_ms: r1(f.blocking),
            script_ms: r1(f.scripts),
            render_ms: r1(f.render),
            other_ms: r1(f.other),
            cause: f.cause,
            slowest_scripts: f.top.map((t) => ({ duration_ms: r1(t.duration), invoker_type: t.invoker_type, function: t.fn, file: t.file })),
        })),
    };
}

/** The typing group, from the probe's `peek`; names of surfaces and causes are the probe's own fixed words. */
export function typingGroup(peek: TypingPeek | null) {
    if (!peek) return { running: false };
    return {
        running: true,
        current_window_ms: peek.current_ms,
        current: peek.current,
        previous_window: peek.previous,
        probe_ms_per_key: Math.round(peek.probe_ms_per_key * 1000) / 1000,
        since_last_key_ms: peek.since_last_key_ms,
    };
}

/** The census group, from the census's `peek`: the top rows of the window in progress and of the last whole one. */
export function censusGroup(peek: CensusPeek | null) {
    if (!peek) return { running: false };
    const clean = <T extends { rows: { group: string; name: string }[] }>(w: T | null): T | null =>
        w && { ...w, rows: w.rows.map((r) => ({ ...r, group: tidy(r.group), name: tidyCensusName(r.name) })) };
    return { running: true, current_window_ms: peek.current_ms, current: clean(peek.current), previous_window: clean(peek.previous) };
}

/** The ipc group: the page's interaction and IPC timings, as the HUD reads them. */
export function ipcGroup() {
    const snap = perfStore.snapshot();
    const q = (x: { count: number; p50: number; p75: number; p95: number; max: number }) => ({ count: x.count, p50_ms: r1(x.p50), p95_ms: r1(x.p95), max_ms: r1(x.max) });
    return {
        long_tasks: q(snap.longTasks),
        long_tasks_last_5s: snap.longTasksLast5s,
        interactions: [...snap.interactions].slice(0, IPC_LISTED).map(([name, x]) => ({ kind: tidy(name), ...q(x) })),
        ipc_slowest_by_p95: perfStore.ipcTop(IPC_LISTED).map(({ key, q: x }) => ({ command: tidy(key), ...q(x) })),
    };
}

/** The page group: the size of the page and whether the person is looking at it. */
export function pageGroup() {
    const mem = (performance as unknown as { memory?: { usedJSHeapSize?: number; totalJSHeapSize?: number } }).memory;
    return {
        dom_nodes: document.getElementsByTagName("*").length,
        panes: document.querySelectorAll('[data-role="pane"]').length,
        js_heap_used_bytes: mem?.usedJSHeapSize ?? null,
        js_heap_total_bytes: mem?.totalJSHeapSize ?? null,
        collections: readCollections().map((c) => ({ ...c, name: tidy(c.name) })),
        visible: document.visibilityState === "visible",
        focused: document.hasFocus(),
        uptime_ms: Math.round(performance.now()),
    };
}

/** The groups a caller asked for, in the schema's order; an unknown name is dropped, and none given means all. */
export function groupsAsked(asked: unknown): AttachGroup[] {
    const list = Array.isArray(asked) ? asked : [];
    const named = ATTACH_GROUPS.filter((g) => list.includes(g));
    return named.length > 0 ? named : [...ATTACH_GROUPS];
}

/** The snapshot: the groups asked for (all by default), each from what the page keeps now. Changes nothing. */
export function snapshot(asked?: unknown): Record<string, unknown> {
    const groups = groupsAsked(asked);
    const now = performance.now();
    const out: Record<string, unknown> = { schema: ATTACH_SCHEMA, taken_at_ms: Math.round(now), groups };
    const panes = typeof document !== "undefined" ? document.querySelectorAll('[data-role="pane"]').length : 0;
    if (groups.includes("frames")) out.frames = framesGroup(now);
    if (groups.includes("typing")) out.typing = typingGroup(typingProbe()?.peek() ?? null);
    if (groups.includes("census")) out.census = censusGroup(census()?.peek(panes) ?? null);
    if (groups.includes("ipc")) out.ipc = ipcGroup();
    if (groups.includes("page")) out.page = pageGroup();
    return out;
}

/** Publishes the API to the host as `window.__agentmux_attach` and starts the frame record. */
export function startAttachApi(): (() => void) | null {
    if (typeof window === "undefined") return null;
    const stopRecord = startFrameRecord();
    (window as unknown as { __agentmux_attach: unknown }).__agentmux_attach = { snapshot };
    return () => {
        stopRecord?.();
        delete (window as unknown as { __agentmux_attach?: unknown }).__agentmux_attach;
    };
}
