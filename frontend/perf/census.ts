// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The re-run census, always on and cheap: how often the page's hot things ran in the last minute, per typing key.
 *
 * The typing probe says that keys were slow and the long-frame lines say which script was slow; neither says how
 * often something ran. Code that is cheap but runs ten times per key is invisible to both. Once a minute, when keys were
 * typed, one `[perf] census` line lists the ten things that ran the most, each as a count and a count per key, and marks
 * with SUSPECT any that ran more than once per key for each pane open. A minute with no keys makes a line too when the
 * page was busy (`IDLE_MUTATIONS_MIN` DOM changes in the sample): `keys=0`, counts without a rate.
 *
 * What is counted, and what it costs:
 * - resize reports (`ro`): every ResizeObserver entry, by its target's element class. A counter bump per entry.
 * - DOM changes (`mut`): nodes added and removed, by the changed element's class and kind of change. Counted only for the
 *   first few seconds of each minute (the sample), because a page-wide mutation observer for the whole minute would tax every write; the
 *   line says so and divides by the keys typed in the sample.
 * - named counts (`count()`): the page's own hot paths say so, one bump each (a websocket message handled).
 * It never records text, ids, titles, paths or attribute values: only element tag names and class names.
 */

const PERF_LOG_PREFIX = "[perf]";
const CENSUS_WINDOW_MS = 60_000;
/** How long of each window the DOM changes are counted. */
export const MUTATION_SAMPLE_MS = 5_000;
/** The things a line lists. */
export const TOP = 10;
/**
 * DOM changes in a window's sample that make a line even when no key was typed (60 a second over the sample): a page
 * that is busy while its person is away is the case the keyed line cannot show, and where idle memory growth is looked for.
 */
export const IDLE_MUTATIONS_MIN = 300;
/** The most distinct names held in a window; more are counted together as `other`. */
const MAX_NAMES = 512;
const LABEL_MAX = 48;

interface Census {
    /** One more `n` of `name` in `group`. */
    count(group: string, name: string, n?: number): void;
    /** A typing key was pressed. */
    key(): void;
    /** Whether DOM changes are being counted now (so the keys typed meanwhile are known). */
    sampling(on: boolean): void;
    /** The window's line, or null when no key was typed and the page was quiet; starts the next window. */
    flush(panes: number): string | null;
    /** The window so far and the last whole one, as numbers; changes nothing (an attached agent reads it). */
    peek(panes: number): CensusPeek;
}

/** One census row as numbers. */
export interface CensusRowStats {
    group: string;
    name: string;
    count: number;
    /** Per typing key (per key typed in the sample, for `mut`); null when no key was typed. */
    per_key: number | null;
    /** More than once per key for each pane open (the line's SUSPECT). */
    suspect: boolean;
}

/** One census window as numbers: the `TOP` rows by count. */
export interface CensusWindowStats {
    keys: number;
    sampled_keys: number;
    panes: number;
    /** Whether DOM changes were counted in the window (they are for the first seconds of each). */
    mutations_sampled: boolean;
    rows: CensusRowStats[];
}

/** What `peek` answers: the window in progress, how long it has run, and the one before it (null until the first minute). */
export interface CensusPeek {
    current: CensusWindowStats;
    current_ms: number;
    previous: CensusWindowStats | null;
}

/** The census rows of a window as numbers: what `formatCensus` writes, ranked the same way. */
export function censusStats(rows: readonly Row[], keys: number, sampledKeys: number, panes: number, sampled: boolean): CensusWindowStats {
    const perPane = Math.max(1, panes);
    const top = [...rows].sort((a, b) => b.n - a.n).slice(0, TOP);
    return {
        keys,
        sampled_keys: sampledKeys,
        panes,
        mutations_sampled: sampled,
        rows: top.map((r) => {
            const k = r.group === "mut" ? sampledKeys : keys;
            const rate = k > 0 ? r.n / k : null;
            return { group: r.group, name: r.name, count: r.n, per_key: rate === null ? null : Math.round(rate * 100) / 100, suspect: rate !== null && rate / perPane > 1 };
        }),
    };
}

/** An element as the census names it: its tag and first class. Never an id, text or attribute value. */
export function labelOf(node: Node | null): string {
    if (!node) return "?";
    if (node.nodeType === 9) return "#document";
    if (node.nodeType !== 1) return node.parentNode ? `#text in ${labelOf(node.parentNode)}` : "#text";
    const el = node as Element;
    const first = el.classList && el.classList.length > 0 ? el.classList[0] : "";
    return (first ? `${el.localName}.${first}` : el.localName).slice(0, LABEL_MAX);
}

interface Row {
    group: string;
    name: string;
    n: number;
}

/** The census line for a window: the `TOP` rows by count. `keys` and `sampledKeys` are the keys typed in the window and in the sample. */
export function formatCensus(rows: readonly Row[], keys: number, sampledKeys: number, panes: number, sampled: boolean): string {
    const top = [...rows].sort((a, b) => b.n - a.n).slice(0, TOP);
    const perPane = Math.max(1, panes);
    const parts = top.map((r) => {
        const k = r.group === "mut" ? sampledKeys : keys;
        const rate = k > 0 ? r.n / k : 0;
        const suspect = k > 0 && rate / perPane > 1 ? "SUSPECT " : "";
        return `${suspect}${r.group} ${r.name} ${r.n} (${k > 0 ? rate.toFixed(2) : "-"}/key)`;
    });
    const note = sampled ? ` mut-sample=${MUTATION_SAMPLE_MS / 1000}s keys-in-sample=${sampledKeys}` : "";
    return `${PERF_LOG_PREFIX} census window=${CENSUS_WINDOW_MS / 1000}s keys=${keys} panes=${panes}${note}: ${parts.join(" | ") || "nothing counted"}`;
}

export function createCensus(): Census {
    let counts = new Map<string, Row>();
    let keys = 0;
    let sampledKeys = 0;
    let inSample = false;
    let sampled = false;
    let mutations = 0;
    let windowStart = performance.now();
    let previous: CensusWindowStats | null = null;
    return {
        peek(panes) {
            return {
                current: censusStats([...counts.values()], keys, sampledKeys, panes, sampled),
                current_ms: Math.round(performance.now() - windowStart),
                previous,
            };
        },
        count(group, name, n = 1) {
            const id = `${group}\u0000${name}`;
            let row = counts.get(id);
            if (!row) {
                if (counts.size >= MAX_NAMES) {
                    const other = `${group}\u0000other`;
                    row = counts.get(other) ?? { group, name: "other", n: 0 };
                    counts.set(other, row);
                } else {
                    row = { group, name, n: 0 };
                    counts.set(id, row);
                }
            }
            row.n += n;
            if (group === "mut") {
                sampled = true;
                mutations += n;
            }
        },
        key() {
            keys++;
            if (inSample) sampledKeys++;
        },
        sampling(on) {
            inSample = on;
        },
        flush(panes) {
            const worth = keys > 0 || mutations >= IDLE_MUTATIONS_MIN;
            const line = worth ? formatCensus([...counts.values()], keys, sampledKeys, panes, sampled) : null;
            previous = censusStats([...counts.values()], keys, sampledKeys, panes, sampled);
            windowStart = performance.now();
            counts = new Map();
            keys = 0;
            sampledKeys = 0;
            sampled = false;
            mutations = 0;
            return line;
        },
    };
}

let active: Census | null = null;
/** The page's census, or null before it starts (and under node). */
export function census(): Census | null {
    return active;
}

/** A resize callback that ran this long or longer (ms) is named in a `[perf] ro-slow` line of its own. */
export const SLOW_RO_MS = 50;
/** The most `ro-slow` lines in one census window. */
export const SLOW_RO_LINES = 6;
/** How many kinds of element a `ro-slow` line lists. */
const SLOW_RO_KINDS = 3;

/**
 * The line for a resize callback that ran for `ms`: how many reports it had and which kinds of element they were for (tag and
 * first class, as the census names them; never text, ids or attributes), the most reported first. The page's long-frame lines
 * can only name the function the browser called, and every resize callback goes through the census's own wrapper, so they all
 * read as the same place; this line says whose reports the slow one was handling.
 */
export function slowResizeLine(ms: number, entries: ArrayLike<{ target: Node | null }>): string {
    const kinds = new Map<string, number>();
    for (let i = 0; i < entries.length; i++) {
        const label = labelOf(entries[i].target);
        kinds.set(label, (kinds.get(label) ?? 0) + 1);
    }
    const top = [...kinds.entries()].sort((x, y) => y[1] - x[1]).slice(0, SLOW_RO_KINDS);
    const list = top.map(([label, n]) => (n > 1 ? `${label} x${n}` : label)).join(", ");
    return `${PERF_LOG_PREFIX} ro-slow ms=${Math.round(ms)} reports=${entries.length} for ${list}`;
}

/**
 * Counts every resize report by target class and names a callback that took `SLOW_RO_MS` or more; the callback still gets exactly
 * what it would have. Returns how to undo it.
 */
function countResizeReports(c: Census): () => void {
    const Native = typeof window !== "undefined" ? window.ResizeObserver : undefined;
    if (!Native) return () => {};
    let windowStart = 0;
    let named = 0;
    class Counting extends Native {
        constructor(callback: ResizeObserverCallback) {
            super((entries, observer) => {
                for (let i = 0; i < entries.length; i++) c.count("ro", labelOf(entries[i].target));
                const began = performance.now();
                try {
                    callback(entries, observer);
                } finally {
                    const ms = performance.now() - began;
                    if (ms >= SLOW_RO_MS) {
                        if (began - windowStart >= CENSUS_WINDOW_MS) {
                            windowStart = began;
                            named = 0;
                        }
                        if (named < SLOW_RO_LINES) {
                            named++;
                            console.warn(slowResizeLine(ms, entries));
                        }
                    }
                }
            });
        }
    }
    window.ResizeObserver = Counting;
    return () => {
        window.ResizeObserver = Native;
    };
}

/** Counts the DOM changes of the first `MUTATION_SAMPLE_MS` of each window. Returns how to stop it. */
function sampleMutations(c: Census): () => void {
    if (typeof MutationObserver === "undefined" || typeof document === "undefined") return () => {};
    const take = (records: MutationRecord[]): void => {
        for (let i = 0; i < records.length; i++) {
            const r = records[i];
            const n = r.type === "childList" ? r.addedNodes.length + r.removedNodes.length : 1;
            if (n > 0) c.count("mut", `${r.type} ${labelOf(r.target)}`, n);
        }
    };
    const observer = new MutationObserver(take);
    let ending: ReturnType<typeof setTimeout> | undefined;
    const begin = (): void => {
        observer.observe(document.documentElement, { childList: true, attributes: true, characterData: true, subtree: true });
        c.sampling(true);
        ending = setTimeout(() => {
            take(observer.takeRecords());
            observer.disconnect();
            c.sampling(false);
        }, MUTATION_SAMPLE_MS);
    };
    begin();
    const timer = setInterval(begin, CENSUS_WINDOW_MS);
    return () => {
        clearInterval(timer);
        clearTimeout(ending);
        observer.disconnect();
        c.sampling(false);
    };
}

/** Starts the census on the page: the counters and a once-a-minute line. Returns how to stop it; null when there is no page. */
export function startCensus(): (() => void) | null {
    if (typeof document === "undefined" || typeof window === "undefined") return null;
    const c = createCensus();
    active = c;
    const stops = [countResizeReports(c), sampleMutations(c)];
    const timer = setInterval(() => {
        const line = c.flush(document.querySelectorAll('[data-role="pane"]').length);
        if (line) console.warn(line);
    }, CENSUS_WINDOW_MS);
    return () => {
        clearInterval(timer);
        for (const s of stops) s();
        if (active === c) active = null;
    };
}
