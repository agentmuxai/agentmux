// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { sameValue } from "./same-value";

describe("sameValue", () => {
    it("takes equal data in new objects as the same", () => {
        expect(sameValue({ a: [1, { b: "x" }], c: null }, { a: [1, { b: "x" }], c: null })).toBe(true);
        expect(sameValue([], [])).toBe(true);
        expect(sameValue(undefined, undefined)).toBe(true);
    });

    it("tells a different value, key set or length apart", () => {
        expect(sameValue({ a: 1 }, { a: 2 })).toBe(false);
        expect(sameValue({ a: 1 }, { a: 1, b: undefined })).toBe(false);
        expect(sameValue({ a: undefined }, { b: undefined })).toBe(false);
        expect(sameValue([1, 2], [1, 2, 3])).toBe(false);
        expect(sameValue([], {})).toBe(false);
        expect(sameValue(null, {})).toBe(false);
    });

    it("does not judge what it cannot read as data", () => {
        expect(sameValue(new Date(0), new Date(0))).toBe(false);
        const deep = (n: number): unknown => (n === 0 ? 1 : { n: deep(n - 1) });
        expect(sameValue(deep(10), deep(10))).toBe(false);
        expect(sameValue(deep(3), deep(3))).toBe(true);
    });
});
