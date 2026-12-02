// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What was written to the page just before a long task.
 *
 * A long task whose time is in no script is the browser bringing style and layout up to date for writes made a moment
 * earlier, often by a script too short to be listed. The long-frame and long-task lines give its length; neither says
 * what was written. So after a long task this samples the page's DOM changes for `SAMPLE_MS`, and for the longest long
 * task that starts inside the sample writes one `[perf] stall-writes` line: how many elements were added and removed and
 * how many attributes and texts changed in the `LEAD_MS` before it, and the changes that weigh the most.
 *
 * Cost: nothing until a long task is seen, then a page-wide mutation observer for `SAMPLE_MS`, at most once in
 * `MIN_GAP_MS`. It never records text, ids or attribute values: element tag and class names and attribute names only.
 */

import { labelOf } from "./census";

const PERF_LOG_PREFIX = "[perf]";
export const SAMPLE_MS = 3_000;
/** At most one line in this long. */
export const MIN_GAP_MS = 5 * 60_000;
/** After a sample that caught no long task, the next one may start this soon. */
export const RETRY_MS = 30_000;
/** A write this long before a long task's start, or during it, is counted as that task's. */
export const LEAD_MS = 250;
/** The changes a line lists. */
const TOP = 8;
/** The most distinct changes held in a sample; more are dropped and the line says so. */
const MAX_WRITES = 4000;

/** `kind`: elements added or removed (`n` elements), an attribute set, or a text changed (`n` times). */
export interface Write {
    t: number;
    kind: "added" | "removed" | "attr" | "text";
    what: string;
    n: number;
}

export interface TaskSeen {
    start: number;
    ms: number;
}

/** The longest long task that starts late enough in the sample for the writes before it to have been seen. */
export function pickTask(tasks: readonly TaskSeen[], sampleStart: number): TaskSeen | null {
    let best: TaskSeen | null = null;
    for (const t of tasks) if (t.start >= sampleStart + LEAD_MS && (!best || t.ms > best.ms)) best = t;
    return best;
}

/** The line for `task`: the writes from `LEAD_MS` before its start to its end. */
export function describeStall(task: TaskSeen, writes: readonly Write[], tasks: number, dropped = 0): string {
    const totals = { added: 0, removed: 0, attr: 0, text: 0 };
    const by = new Map<string, number>();
    for (const w of writes) {
        if (w.t < task.start - LEAD_MS || w.t > task.start + task.ms) continue;
        totals[w.kind] += w.n;
        const key = `${w.kind} ${w.what}`;
        by.set(key, (by.get(key) ?? 0) + w.n);
    }
    const top = [...by.entries()].sort((a, b) => b[1] - a[1]).slice(0, TOP).map(([k, n]) => `${k} ${n}`);
    const note = dropped > 0 ? ` dropped=${dropped}` : "";
    return (
        `${PERF_LOG_PREFIX} stall-writes task=${Math.round(task.ms)}ms sample=${SAMPLE_MS / 1000}s long-tasks=${tasks}${note}: ` +
        `added ${totals.added} elements, removed ${totals.removed}, attributes ${totals.attr}, texts ${totals.text}` +
        (top.length > 0 ? ` | ${top.join(" | ")}` : "")
    );
}

/** The elements a node brings or takes with it: itself and what is under it. A text node is none. */
function elementsIn(node: Node): number {
    if (node.nodeType !== 1) return 0;
    return 1 + (node as Element).getElementsByTagName("*").length;
}

/** One observer callback's records as writes at `t`, each distinct change once. */
export function writesOf(records: readonly MutationRecord[], t: number): Write[] {
    const by = new Map<string, Write>();
    const add = (kind: Write["kind"], what: string, n: number): void => {
        if (n <= 0) return;
        const key = `${kind} ${what}`;
        const held = by.get(key);
        if (held) held.n += n;
        else by.set(key, { t, kind, what, n });
    };
    // A subtree is counted whole at its top, so an element put into (or taken out of) one that this batch also added
    // (or removed) is already in that count.
    const added = new Set<Node>();
    const removed = new Set<Node>();
    for (const r of records) {
        if (r.type !== "childList") continue;
        for (const n of r.addedNodes) if (n.nodeType === 1) added.add(n);
        for (const n of r.removedNodes) if (n.nodeType === 1) removed.add(n);
    }
    const isTop = (n: Node, set: ReadonlySet<Node>): boolean => {
        for (let p = n.parentNode; p; p = p.parentNode) if (set.has(p)) return false;
        return true;
    };
    for (const n of added) if (isTop(n, added)) add("added", labelOf(n), elementsIn(n));
    for (const n of removed) if (isTop(n, removed)) add("removed", labelOf(n), elementsIn(n));
    for (const r of records) {
        if (r.type === "attributes") add("attr", `${r.attributeName ?? "?"} ${labelOf(r.target)}`, 1);
        else if (r.type === "characterData") add("text", labelOf(r.target), 1);
        else for (const n of r.addedNodes) if (n.nodeType !== 1) add("text", labelOf(r.target), 1);
    }
    return [...by.values()];
}

export interface StallWrites {
    /** A long task ended; `start` is when it began (the page's clock). */
    task(start: number, ms: number): void;
    stop(): void;
}

export interface StallWritesOptions {
    log: (line: string) => void;
    now?: () => number;
    later?: (fn: () => void, ms: number) => unknown;
    cancel?: (handle: unknown) => void;
}

export function createStallWrites(opts: StallWritesOptions): StallWrites {
    const now = opts.now ?? (() => performance.now());
    const later = opts.later ?? ((fn, ms) => setTimeout(fn, ms));
    const cancel = opts.cancel ?? ((h) => clearTimeout(h as ReturnType<typeof setTimeout>));
    let writes: Write[] = [];
    let tasks: TaskSeen[] = [];
    let dropped = 0;
    let sampleStart: number | null = null;
    let nextAllowed = 0;
    let ending: unknown = null;
    const take = (records: MutationRecord[]): void => {
        for (const w of writesOf(records, now())) {
            if (writes.length < MAX_WRITES) writes.push(w);
            else dropped++;
        }
    };
    const observer = typeof MutationObserver !== "undefined" ? new MutationObserver(take) : null;
    const end = (): void => {
        ending = null;
        if (!observer || sampleStart === null) return;
        take(observer.takeRecords());
        observer.disconnect();
        const picked = pickTask(tasks, sampleStart);
        if (picked) opts.log(describeStall(picked, writes, tasks.length, dropped));
        nextAllowed = now() + (picked ? MIN_GAP_MS : RETRY_MS);
        writes = [];
        tasks = [];
        dropped = 0;
        sampleStart = null;
    };
    return {
        task(start, ms) {
            if (!observer || typeof document === "undefined") return;
            if (sampleStart !== null) {
                tasks.push({ start, ms });
                return;
            }
            const t = now();
            // A task reported long after it ran (the entries buffered from before the page was ready) starts nothing.
            if (t < nextAllowed || t - (start + ms) > 1000) return;
            sampleStart = t;
            observer.observe(document.documentElement, { childList: true, attributes: true, characterData: true, subtree: true });
            ending = later(end, SAMPLE_MS);
        },
        stop() {
            if (ending !== null) cancel(ending);
            ending = null;
            observer?.disconnect();
            sampleStart = null;
        },
    };
}

let active: StallWrites | null = null;
/** The page's sampler, or null before it starts. */
export function stallWrites(): StallWrites | null {
    return active;
}

/** Starts the sampler on the page. Returns how to stop it; null when there is no page. */
export function startStallWrites(): (() => void) | null {
    if (typeof document === "undefined" || typeof MutationObserver === "undefined") return null;
    const s = createStallWrites({ log: (line) => console.warn(line) });
    active = s;
    return () => {
        s.stop();
        if (active === s) active = null;
    };
}
