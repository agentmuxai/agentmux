// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What arrived just before a window-tab switch, for the switch's `[perf] tab-switch-dirty` line (tab-actions.ts): the
 * websocket events and Vault calls of the last second, counted by kind in 100 ms buckets, read at the click, so the line
 * says what the page was busy with when the person pressed. Counts, not a list of events: a burst of thousands of
 * events a second costs the same few buckets, and nothing is dropped from the window. Nothing here changes how a
 * switch runs.
 */

/** How far back `dirtyAtClick` looks (to the nearest bucket). */
export const DIRTY_WINDOW_MS = 1000;
/** The width of one bucket. */
export const BUCKET_MS = 100;
/** Buckets kept: the window and a margin. */
const BUCKETS_MAX = DIRTY_WINDOW_MS / BUCKET_MS + 10;

interface Bucket {
    index: number;
    counts: Map<string, number>;
}
let buckets: Bucket[] = [];

/** Records one arrival (a websocket event, a Vault call). Cheap: a map increment on the newest bucket. */
export function noteSwitchActivity(kind: string, now: number = performance.now()): void {
    const index = Math.floor(now / BUCKET_MS);
    let last = buckets[buckets.length - 1];
    if (last === undefined || last.index < index) {
        last = { index, counts: new Map() };
        buckets.push(last);
        if (buckets.length > BUCKETS_MAX) buckets = buckets.slice(buckets.length - BUCKETS_MAX);
    } else if (last.index > index) {
        // A clock that stepped back, or a test: find its bucket, or drop it.
        last = buckets.find((b) => b.index === index);
        if (last === undefined) return;
    }
    last.counts.set(kind, (last.counts.get(kind) ?? 0) + 1);
}

/** What arrived in the second before `clickedAt`, as `kind:count` pairs by count, most first (up to `top`). */
export function dirtyAtClick(clickedAt: number, top = 4): { total: number; mix: string } {
    const from = Math.floor((clickedAt - DIRTY_WINDOW_MS) / BUCKET_MS);
    const to = Math.floor(clickedAt / BUCKET_MS);
    const counts = new Map<string, number>();
    let total = 0;
    for (const b of buckets) {
        if (b.index < from || b.index > to) continue;
        for (const [kind, n] of b.counts) {
            total += n;
            counts.set(kind, (counts.get(kind) ?? 0) + n);
        }
    }
    const mix = [...counts]
        .sort((a, b) => b[1] - a[1])
        .slice(0, top)
        .map(([k, c]) => `${k}:${c}`)
        .join(",");
    return { total, mix };
}

/** Test seam. */
export function resetSwitchActivity(): void {
    buckets = [];
}
