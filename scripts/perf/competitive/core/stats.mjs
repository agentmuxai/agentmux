// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The statistics the competitive benchmark reports and the one rule it claims by.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 4, 9.

/** The smallest gap, in percent of the other median, that may be called a difference. */
export const CLAIM_MIN_PCT = 10;

const finite = (values) => values.filter((v) => typeof v === "number" && Number.isFinite(v));

/** The median of the finite numbers in `values`; null when there are none. */
export function median(values) {
    const v = finite(values).sort((a, b) => a - b);
    if (v.length === 0) return null;
    const mid = v.length >> 1;
    return v.length % 2 ? v[mid] : (v[mid - 1] + v[mid]) / 2;
}

/** `{ n, min, max, median }` over the finite numbers in `values`; every field null but `n` when there are none. */
export function summarize(values) {
    const v = finite(values).sort((a, b) => a - b);
    if (v.length === 0) return { n: 0, min: null, max: null, median: null };
    return { n: v.length, min: v[0], max: v[v.length - 1], median: median(v) };
}

/**
 * The slope of the least-squares line through `points` ([x, y] pairs), in y per x; null with fewer than two points
 * or when every x is the same.
 */
export function slope(points) {
    const p = points.filter(([x, y]) => Number.isFinite(x) && Number.isFinite(y));
    if (p.length < 2) return null;
    const mx = p.reduce((s, [x]) => s + x, 0) / p.length;
    const my = p.reduce((s, [, y]) => s + y, 0) / p.length;
    const den = p.reduce((s, [x]) => s + (x - mx) ** 2, 0);
    if (den === 0) return null;
    return p.reduce((s, [x, y]) => s + (x - mx) * (y - my), 0) / den;
}

/**
 * What may be said of `a` against `b` (two `summarize` results). A difference is claimed only when the runs' ranges do not
 * overlap AND the medians differ by `minPct` percent of the smaller median or more, so the answer does not depend on which side
 * is `a`. Anything else is "no difference beyond the spread", which is also the answer when either side has no runs or the
 * smaller median is 0.
 * Returns `{ verdict: "lower" | "higher" | "no-difference-beyond-spread", pct }`, `pct` being (a - b) as a percent of the smaller
 * median, or null.
 */
export function compare(a, b, minPct = CLAIM_MIN_PCT) {
    const none = { verdict: "no-difference-beyond-spread", pct: null };
    if (!a || !b || !a.n || !b.n) return none;
    const base = Math.min(a.median, b.median);
    if (!(base > 0)) return none;
    const pct = ((a.median - b.median) / base) * 100;
    const overlap = a.min <= b.max && b.min <= a.max;
    if (overlap || Math.abs(pct) < minPct) return { verdict: "no-difference-beyond-spread", pct };
    return { verdict: pct < 0 ? "lower" : "higher", pct };
}
