// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";
import { PAGE, TAG, classifyFrame, summarize } from "./analyze.mjs";
import { frameCutter, parseArgs, rectAt } from "./probe.mjs";

const make = (w, h, fill = [20, 20, 20]) => {
    const a = new Uint8Array(w * h * 3);
    for (let i = 0; i < w * h; i++) a.set(fill, i * 3);
    return a;
};
const paint = (a, w, x0, y0, x1, y1, c) => {
    for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) a.set(c, (y * w + x) * 3);
};

describe("classifyFrame", () => {
    it("a red page with a green tag inside has no holes", () => {
        const w = 40, h = 30, a = make(w, h);
        paint(a, w, 5, 5, 34, 24, PAGE);
        paint(a, w, 28, 18, 34, 24, TAG);
        const f = classifyFrame(a, w, h);
        expect(f.tag.n).toBe(49);
        expect(f.holes).toBe(0);
        expect([f.page.x0, f.page.y0, f.page.x1, f.page.y1]).toEqual([5, 5, 34, 24]);
    });

    it("a band of the pane background beside the tag is a hole", () => {
        const w = 40, h = 30, a = make(w, h);
        paint(a, w, 5, 5, 34, 24, PAGE);
        paint(a, w, 28, 18, 34, 24, TAG);
        paint(a, w, 24, 18, 27, 24, [20, 20, 20]);
        expect(classifyFrame(a, w, h).holes).toBe(28);
    });
});

describe("summarize", () => {
    it("counts a page that stopped short of the pane", () => {
        const w = 40, h = 30, a = make(w, h);
        paint(a, w, 5, 5, 24, 24, PAGE);
        paint(a, w, 18, 18, 24, 24, TAG);
        const s = summarize([classifyFrame(a, w, h)], [{ x: 5, y: 5, w: 30, h: 20 }]);
        expect(s.shortFrames).toBe(1);
        expect(s.holeFrames).toBe(0);
    });

    it("counts a frame with no tag", () => {
        const w = 20, h = 20, a = make(w, h);
        paint(a, w, 2, 2, 17, 17, PAGE);
        expect(summarize([classifyFrame(a, w, h)], [null]).missingTag).toBe(1);
    });
});

describe("probe helpers", () => {
    it("parseArgs reads values and bare flags", () => {
        expect(parseArgs(["--cdp", "9223", "--list", "--label", "main-100"])).toEqual({ cdp: "9223", list: true, label: "main-100" });
    });

    it("frameCutter cuts a stream into whole frames across chunk borders", () => {
        const got = [];
        const push = frameCutter(4, (f) => got.push([...f]));
        push(Buffer.from([1, 2, 3]));
        push(Buffer.from([4, 5, 6, 7, 8, 9]));
        expect(got).toEqual([[1, 2, 3, 4], [5, 6, 7, 8]]);
    });

    it("rectAt gives the rect in force at a time", () => {
        const rows = [[0, 0, 0, 100, 50], [16, 0, 0, 110, 50], [33, 0, 0, 120, 50]];
        expect(rectAt(rows, 20)).toEqual({ x: 0, y: 0, w: 110, h: 50 });
        expect(rectAt(rows, -1)).toBeNull();
    });
});
