// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { CodeToken } from "./highlight";
import { applyInSlices, sliceEnds, SPANS_PER_SLICE } from "./token-slices";

const line = (n: number): CodeToken[] => Array.from({ length: n }, (_, i) => ({ content: `t${i}` }));

describe("where the slices of a highlighted block end", () => {
    it("is one slice when the block has no more spans than a slice holds", () => {
        expect(sliceEnds([line(10), line(10)])).toEqual([2]);
        expect(sliceEnds(Array.from({ length: 40 }, () => line(10)))).toEqual([40]);
        expect(sliceEnds([])).toEqual([0]);
    });

    it("cuts a long block into slices of about the budget, whole lines, in order", () => {
        const lines = Array.from({ length: 300 }, () => line(9)); // 2,700 spans
        const ends = sliceEnds(lines);
        expect(ends[ends.length - 1]).toBe(300);
        expect(ends.length).toBeGreaterThan(5);
        let from = 0;
        for (const end of ends) {
            const spans = lines.slice(from, end).reduce((n, l) => n + l.length, 0);
            expect(end).toBeGreaterThan(from);
            expect(spans).toBeLessThanOrEqual(SPANS_PER_SLICE);
            from = end;
        }
    });

    it("gives a line over the budget a slice of its own, and counts an unhighlighted line as one span", () => {
        expect(sliceEnds([line(5), line(1000), line(5)], 100)).toEqual([1, 2, 3]);
        expect(sliceEnds([null, null, null], 2)).toEqual([2, 3]);
    });
});

describe("applying the slices a frame at a time", () => {
    function rig(waiting: () => boolean = () => false) {
        const applied: number[] = [];
        const queue: (() => void)[] = [];
        let cancelled = false;
        applyInSlices([2, 5, 9], (n) => applied.push(n), (step) => queue.push(step), () => cancelled, waiting);
        return { applied, frame: () => queue.splice(0).forEach((s) => s()), cancel: () => (cancelled = true), queue };
    }

    it("applies the first at once and one more each frame, ending on the whole block", () => {
        const r = rig();
        expect(r.applied).toEqual([2]);
        r.frame();
        expect(r.applied).toEqual([2, 5]);
        r.frame();
        expect(r.applied).toEqual([2, 5, 9]);
        expect(r.queue).toHaveLength(0);
    });

    it("applies a single slice in one go and asks for no frame", () => {
        const applied: number[] = [];
        let asked = 0;
        applyInSlices([7], (n) => applied.push(n), () => void asked++, () => false);
        expect(applied).toEqual([7]);
        expect(asked).toBe(0);
    });

    it("stops when cancelled, and waits a frame while the person is typing", () => {
        const a = rig();
        a.cancel();
        a.frame();
        expect(a.applied).toEqual([2]);
        let typing = true;
        const b = rig(() => typing);
        b.frame();
        b.frame();
        expect(b.applied).toEqual([2]);
        typing = false;
        b.frame();
        expect(b.applied).toEqual([2, 5]);
    });
});
