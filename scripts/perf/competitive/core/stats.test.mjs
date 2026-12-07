// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { compare, median, slope, summarize } from "./stats.mjs";

describe("median and summarize", () => {
    it("take the middle, the mean of the two middles, and ignore what is not a finite number", () => {
        expect(median([3, 1, 2])).toBe(2);
        expect(median([4, 1, 2, 3])).toBe(2.5);
        expect(median([1, NaN, null, undefined, Infinity, 5])).toBe(3);
        expect(median([])).toBeNull();
        expect(summarize([5, 1, 9])).toEqual({ n: 3, min: 1, max: 9, median: 5 });
        expect(summarize([])).toEqual({ n: 0, min: null, max: null, median: null });
    });
});

describe("slope", () => {
    it("is the least-squares slope of y on x", () => {
        expect(slope([[0, 10], [5, 20], [10, 30]])).toBeCloseTo(2);
        expect(slope([[0, 5], [1, 5], [2, 5]])).toBeCloseTo(0);
    });
    it("is null with too few points or one x", () => {
        expect(slope([[0, 1]])).toBeNull();
        expect(slope([[1, 1], [1, 2]])).toBeNull();
        expect(slope([])).toBeNull();
    });
});

describe("compare: the claim rule", () => {
    const a = summarize([100, 102, 104]);
    it("claims a gap only when the ranges do not overlap and the medians differ by 10 percent or more", () => {
        expect(compare(a, summarize([200, 205, 210]))).toMatchObject({ verdict: "lower" });
        expect(compare(summarize([200, 205, 210]), a)).toMatchObject({ verdict: "higher" });
    });
    it("does not claim when the ranges overlap, even with a large median gap", () => {
        const wide = summarize([90, 150, 300]);
        expect(compare(summarize([200, 210, 220]), wide).verdict).toBe("no-difference-beyond-spread");
    });
    it("does not claim a gap under 10 percent although the ranges are apart", () => {
        const r = compare(summarize([105, 106, 107]), summarize([100, 101, 102]));
        expect(r.verdict).toBe("no-difference-beyond-spread");
        expect(r.pct).toBeCloseTo(4.9, 0);
    });
    it("treats exactly the minimum as a difference", () => {
        expect(compare(summarize([110]), summarize([100])).verdict).toBe("higher");
    });
    it("makes no claim when a side has no runs or a zero median", () => {
        expect(compare(summarize([]), a)).toEqual({ verdict: "no-difference-beyond-spread", pct: null });
        expect(compare(a, summarize([0, 0])).verdict).toBe("no-difference-beyond-spread");
        expect(compare(null, a).pct).toBeNull();
    });
});
