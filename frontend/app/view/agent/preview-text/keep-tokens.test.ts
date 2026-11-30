// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { CodeToken } from "./highlight";
import { carryTokens, reuseTokens, sameTokens, type KeptTokens } from "./keep-tokens";
import type { PreviewDoc } from "./types";

const tok = (content: string, color = "#111"): CodeToken => ({ content, vars: { "--shiki-dark": color, "--shiki-light": color } });
const doc = (texts: string[], lang = "ts"): PreviewDoc => ({ kind: "code", lang, lines: texts.map((text) => ({ text })) });
const keptOf = (d: PreviewDoc, tokens: (CodeToken[] | null)[]): KeptTokens => ({ kind: d.kind, lang: d.lang, lines: d.lines, tokens });

describe("sameTokens", () => {
    it("is true for the same runs and false for a changed text or colour", () => {
        expect(sameTokens([tok("a"), tok("b")], [tok("a"), tok("b")])).toBe(true);
        expect(sameTokens([tok("a")], [tok("a"), tok("b")])).toBe(false);
        expect(sameTokens([tok("a")], [tok("x")])).toBe(false);
        expect(sameTokens([tok("a", "#111")], [tok("a", "#222")])).toBe(false);
        expect(sameTokens([{ content: "a" }], [{ content: "a" }])).toBe(true);
    });
});

describe("carryTokens", () => {
    const first = doc(["one", "two"]);
    const t0 = [tok("one")];
    const t1 = [tok("two")];

    it("carries tokens for lines whose text is unchanged, by position, and nothing for the rest", () => {
        const next = carryTokens(keptOf(first, [t0, t1]), doc(["one", "two", "three"]));
        expect(next).toEqual([t0, t1, null]);
        expect(next![0]).toBe(t0);
        expect(carryTokens(keptOf(first, [t0, t1]), doc(["two", "three"]))).toBeNull();
    });

    it("carries nothing to another language or kind, or from nothing", () => {
        expect(carryTokens(keptOf(first, [t0, t1]), doc(["one", "two"], "py"))).toBeNull();
        expect(carryTokens(keptOf(first, [t0, t1]), { ...doc(["one", "two"]), kind: "diff" })).toBeNull();
        expect(carryTokens(null, first)).toBeNull();
    });

    it("tells a diff's added line from a context line of the same text", () => {
        const d: PreviewDoc = { kind: "diff", lang: "ts", lines: [{ text: "x", marker: "+" }] };
        const e: PreviewDoc = { kind: "diff", lang: "ts", lines: [{ text: "x", marker: " " }] };
        expect(carryTokens(keptOf(d, [t0]), e)).toBeNull();
    });
});

describe("reuseTokens", () => {
    it("keeps the shown array for an unchanged line and takes the new one for a changed line", () => {
        const shown = [[tok("a")], [tok("b")], null];
        const next = [[tok("a")], [tok("B")], [tok("c")]];
        const out = reuseTokens(shown, next)!;
        expect(out[0]).toBe(shown[0]);
        expect(out[1]).toBe(next[1]);
        expect(out[2]).toBe(next[2]);
    });

    it("passes the resolved tokens through when nothing was shown, and null through when nothing resolved", () => {
        const next = [[tok("a")]];
        expect(reuseTokens(null, next)).toBe(next);
        expect(reuseTokens([[tok("a")]], null)).toBeNull();
    });
});
