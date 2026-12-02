// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The flight recorder: the last 15 seconds of what the page was doing, written out as one record when a stall of 250 ms or more
 * happens (or on a person's command), so a stall is explained by what ran around it and not only by its length.
 *
 * It holds small facts, never content: a long frame's length, its cause class and its slowest scripts' names (function and file),
 * a long task's length, a key's time to its painted frame and the surface it went to, an IPC call's command name and time, and
 * named event counts per second (a websocket message handled, a stream flush). No text, no title, no path of the user's.
 *
 * Cost: a key or a count is one small object or one counter bump, well under the typing probe's 0.2 ms a key budget (the probe
 * is where it is measured). Nothing runs on a timer while idle; a record is written at most once in `MIN_GAP_MS`, a short
 * `SETTLE_MS` after the stall so the frames that report late (a long frame's entry reaches the page after the frame) are in it.
 */

import { describeScript, classifyFrame, splitFrame, type FrameCause, type LongFrame } from "./long-frames";

const PERF_LOG_PREFIX = "[perf]";
/** How far back a record reaches. */
export const WINDOW_MS = 15_000;
/** A key to paint, a long frame or a long task at or over this triggers a record. */
export const STALL_MS = 250;
/** The wait after a stall before the record is written, for the entries that arrive after it. */
export const SETTLE_MS = 750;
/** At most one stall record in this long: a janky minute is one record, not one a frame. */
export const MIN_GAP_MS = 30_000;
/** What the recorder holds, and what a record carries. */
const MAX_ENTRIES = 1200;
const MAX_RECORD_ENTRIES = 60;
/** A reading a second for the window, with room to spare. */
const MAX_HOST_SAMPLES = 30;
const MAX_LINE_CHARS = 7000;
/** Scripts named per frame. */
const TOP_SCRIPTS = 3;

export type FlightEntry =
    | { t: number; k: "frame"; ms: number; cause: FrameCause; scripts: string[]; render?: number; style?: number; other?: number }
    | { t: number; k: "task"; ms: number; who?: string }
    | { t: number; k: "key"; ms: number; surface: string }
    | { t: number; k: "ipc"; ms: number; command: string; to?: number; host?: number; back?: number };

/** Where an IPC call's time went (frontend/perf/index.ts `ipcSplit`): to the host, in the host, back to the page. */
export interface IpcSplit {
    to?: number;
    host: number;
    back?: number;
}

/** One reading of the host machine's load (the status bar's system telemetry), at `t`. */
export interface HostSample {
    t: number;
    cpu: number;
    /** This server's and the desktop host's own CPU (percent of the machine), when the host reports them. */
    srv?: number;
    cef?: number;
}

/** A host CPU this high, or an IPC leg this long (ms), puts the stall on the host side rather than the page. */
export const HOST_BUSY_CPU = 90;
export const IPC_WAIT_MS = 100;

export interface FlightRecorder {
    /** A long animation frame was seen. */
    frame(frame: LongFrame): void;
    /** A long task (50 ms or more) ended; `startTime` is when it began. `who` is the browser's word for whose task it
     *  was (the Long Tasks API's entry name: `self`, `same-origin-descendant`, `multiple-contexts`, `unknown`, ...). */
    task(ms: number, startTime: number, who?: string): void;
    /** A typed key reached its painted frame `ms` after it was pressed, on `surface`. */
    key(surface: string, ms: number): void;
    /** An IPC call to the host took `ms`. */
    ipc(command: string, ms: number, split?: IpcSplit): void;
    /** The host machine's CPU (percent) as the status bar's telemetry reports it, so a stall can be told from a busy host. */
    host(cpu: number, procs?: { srv?: number; cef?: number }): void;
    /** Counts a named event (`n` times): a websocket message handled, a stream flush. */
    count(name: string, n?: number): void;
    /** The record for the last `WINDOW_MS`, as the log line, or null when there is nothing in it. Does not log. */
    snapshot(reason: string): string | null;
    /** Writes the record now (a person's command), whatever the gap since the last one. */
    dump(reason: string): void;
    /** Cancels a pending record. */
    stop(): void;
    /** How much is held right now (entries, and seconds of counts), for the bound's test. */
    held(): { entries: number; seconds: number };
}

export interface FlightRecorderOptions {
    log: (line: string) => void;
    now?: () => number;
    /** For tests: how a delayed call is made; defaults to setTimeout. */
    later?: (fn: () => void, ms: number) => unknown;
    cancel?: (handle: unknown) => void;
}

const round = (n: number): number => Math.round(n);

function percentile(sorted: readonly number[], p: number): number {
    if (sorted.length === 0) return 0;
    return sorted[Math.min(sorted.length - 1, Math.max(0, Math.ceil((p / 100) * sorted.length) - 1))];
}

/** The record's log line for the entries and counts held at `end`, or null when there are none. Pure: the recorder trims first. */
export function sideOf(entries: readonly FlightEntry[], host: readonly HostSample[]): "ipc-wait" | "host-busy" | "page" {
    const waited = entries.some((e) => e.k === "ipc" && ((e.to ?? 0) >= IPC_WAIT_MS || (e.back ?? 0) >= IPC_WAIT_MS || (e.host ?? 0) >= IPC_WAIT_MS));
    if (waited) return "ipc-wait";
    return host.some((h) => h.cpu >= HOST_BUSY_CPU) ? "host-busy" : "page";
}

/** The host machine's load over the record's window, or null when the page had no reading. */
function hostSummary(host: readonly HostSample[]): { n: number; avg: number; peak: number; srvPeak?: number; cefPeak?: number } | null {
    if (host.length === 0) return null;
    const sum = host.reduce((a, h) => a + h.cpu, 0);
    const out: { n: number; avg: number; peak: number; srvPeak?: number; cefPeak?: number } = {
        n: host.length,
        avg: Math.round(sum / host.length),
        peak: Math.round(Math.max(...host.map((h) => h.cpu))),
    };
    const srv = host.flatMap((h) => (h.srv == null ? [] : [h.srv]));
    const cef = host.flatMap((h) => (h.cef == null ? [] : [h.cef]));
    if (srv.length > 0) out.srvPeak = Math.round(Math.max(...srv));
    if (cef.length > 0) out.cefPeak = Math.round(Math.max(...cef));
    return out;
}

export function buildRecord(entries: readonly FlightEntry[], counts: ReadonlyMap<number, ReadonlyMap<string, number>>, end: number, reason: string, host: readonly HostSample[] = []): string | null {
    if (entries.length === 0 && counts.size === 0) return null;
    const keys = entries.filter((e): e is Extract<FlightEntry, { k: "key" }> => e.k === "key").map((e) => e.ms).sort((a, b) => a - b);
    // The entries kept are the biggest ones, in time order: a record is for what was slow.
    const kept = entries
        .filter((e) => e.k !== "key" || e.ms >= 50)
        .sort((a, b) => b.ms - a.ms)
        .slice(0, MAX_RECORD_ENTRIES)
        .sort((a, b) => a.t - b.t)
        .map((e) => ({ ...e, t: round(e.t - end) }));
    const totals: Record<string, { total: number; peak: number }> = {};
    for (const perName of counts.values()) {
        for (const [name, n] of perName) {
            const c = (totals[name] ??= { total: 0, peak: 0 });
            c.total += n;
            c.peak = Math.max(c.peak, n);
        }
    }
    const record = {
        reason,
        windowS: round(WINDOW_MS / 1000),
        keys: { n: keys.length, p50: round(percentile(keys, 50)), p99: round(percentile(keys, 99)), worst: round(keys.at(-1) ?? 0) },
        counts: totals,
        side: sideOf(entries, host),
        ...(host.length > 0 ? { host: hostSummary(host) } : {}),
        entries: kept,
    };
    let json = JSON.stringify(record);
    // Over the line cap: fewer entries, never a cut-off JSON.
    for (let n = kept.length; json.length > MAX_LINE_CHARS && n > 0; n = Math.floor(n / 2)) {
        json = JSON.stringify({ ...record, entries: kept.slice(-n), droppedEntries: kept.length - n });
    }
    return `${PERF_LOG_PREFIX} stall-record ${json}`;
}

/** The entries at or after `cutoff` (they are in time order). */
function keepFrom<T extends { t: number }>(list: T[], cutoff: number): T[] {
    let i = 0;
    while (i < list.length && list[i].t < cutoff) i++;
    return i > 0 ? list.slice(i) : list;
}

/** A slow IPC call's entry, with where its time went when the host said. */
function ipcEntry(t: number, command: string, ms: number, split?: IpcSplit): FlightEntry {
    const e: FlightEntry = { t, k: "ipc", ms: round(ms), command };
    if (split) {
        if (split.to != null) e.to = round(split.to);
        e.host = round(split.host);
        if (split.back != null) e.back = round(split.back);
    }
    return e;
}

export function createFlightRecorder(opts: FlightRecorderOptions): FlightRecorder {
    const now = opts.now ?? (() => performance.now());
    const later = opts.later ?? ((fn, ms) => setTimeout(fn, ms));
    const cancel = opts.cancel ?? ((h) => clearTimeout(h as ReturnType<typeof setTimeout>));
    let entries: FlightEntry[] = [];
    /** Counts per whole second (a second's index from `now()`), per name. */
    let counts = new Map<number, Map<string, number>>();
    let hostSamples: HostSample[] = [];
    let sinceTrim = 0;
    let pending: unknown = null;
    let lastRecordAt = -Infinity;

    const trim = (): void => {
        const cutoff = now() - WINDOW_MS;
        entries = keepFrom(entries, cutoff);
        if (entries.length > MAX_ENTRIES) entries = entries.slice(entries.length - MAX_ENTRIES);
        hostSamples = keepFrom(hostSamples, cutoff);
        const oldest = Math.floor(cutoff / 1000);
        for (const s of counts.keys()) if (s < oldest) counts.delete(s);
    };
    const add = (e: FlightEntry): void => {
        entries.push(e);
        if (++sinceTrim >= 128) {
            sinceTrim = 0;
            trim();
        }
    };

    const arm = (reason: string): void => {
        const t = now();
        if (pending !== null || t - lastRecordAt < MIN_GAP_MS) return;
        pending = later(() => {
            pending = null;
            lastRecordAt = now();
            const line = snapshot(reason);
            if (line) opts.log(line);
        }, SETTLE_MS);
    };

    function snapshot(reason: string): string | null {
        trim();
        return buildRecord(entries, counts, now(), reason, hostSamples);
    }
    return {
        frame(frame) {
            const scripts = [...(frame.scripts ?? [])].sort((a, b) => b.duration - a.duration).slice(0, TOP_SCRIPTS).map(describeScript);
            const e: FlightEntry = { t: frame.startTime, k: "frame", ms: round(frame.duration), cause: classifyFrame(frame), scripts };
            const end = frame.startTime + frame.duration;
            if (frame.renderStart) e.render = round(end - frame.renderStart);
            if (frame.styleAndLayoutStart) e.style = round(end - frame.styleAndLayoutStart);
            const other = round(splitFrame(frame).other);
            if (other > 0) e.other = other;
            add(e);
            if (frame.duration >= STALL_MS) arm("long-frame");
        },
        task(ms, startTime, who) {
            add(who ? { t: startTime, k: "task", ms: round(ms), who } : { t: startTime, k: "task", ms: round(ms) });
            if (ms >= STALL_MS) arm("long-task");
        },
        key(surface, ms) {
            add({ t: now(), k: "key", ms: round(ms), surface });
            if (ms >= STALL_MS) arm("key-to-paint");
        },
        ipc(command, ms, split) {
            // Only the slow ones are kept: a fast call is not what a stall is about.
            if (ms >= 16) add(ipcEntry(now(), command, ms, split));
        },
        host(cpu, procs) {
            hostSamples.push({ t: now(), cpu, ...(procs?.srv != null ? { srv: procs.srv } : {}), ...(procs?.cef != null ? { cef: procs.cef } : {}) });
            if (hostSamples.length > MAX_HOST_SAMPLES) hostSamples = hostSamples.slice(hostSamples.length - MAX_HOST_SAMPLES);
        },
        count(name, n = 1) {
            const s = Math.floor(now() / 1000);
            let perName = counts.get(s);
            if (!perName) {
                // A new second: drop the seconds that left the window, so counting alone never grows the map.
                counts.set(s, (perName = new Map()));
                trim();
            }
            perName.set(name, (perName.get(name) ?? 0) + n);
        },
        snapshot,
        dump(reason) {
            const line = snapshot(reason);
            if (line) {
                lastRecordAt = now();
                opts.log(line);
            }
        },
        stop() {
            if (pending !== null) cancel(pending);
            pending = null;
        },
        held: () => ({ entries: entries.length, seconds: counts.size }),
    };
}

/** The page's one recorder: the sources (observers, the typing probe, the IPC wrapper) feed it, and nothing else holds state. */
let recorder: FlightRecorder | null = null;

export function startFlightRecorder(): () => void {
    if (recorder) return () => {};
    const r = createFlightRecorder({ log: (line) => console.warn(line) });
    recorder = r;
    return () => {
        r.stop();
        if (recorder === r) recorder = null;
    };
}

/** The page's recorder, or null before it starts (and under node), so a source is a no-op without it. */
export function flightRecorder(): FlightRecorder | null {
    return recorder;
}
