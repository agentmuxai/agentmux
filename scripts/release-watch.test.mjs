// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { code, render, span } from "./release-watch.mjs";

const PUBLISHED = "2026-12-04T10:00:00Z";
const at = (min) => Date.parse(PUBLISHED) + min * 60_000;
const ok = { status: "ok", detail: "" };
const behind = { status: "behind", detail: "serves 0.60.54, release is 0.60.55" };

describe("release-watch render", () => {
    it("says nothing when every channel is ok or switched off", () => {
        expect(render({ tag: "v0.60.55", publishedAt: PUBLISHED, results: { a: ok, b: { status: "off", detail: "x" } }, now: at(500) })).toBe("");
    });

    it("says nothing while a channel is still inside its bound", () => {
        expect(render({ tag: "v0.60.55", publishedAt: PUBLISHED, results: { homebrew: behind }, now: at(29) })).toBe("");
        expect(render({ tag: "v0.60.55", publishedAt: PUBLISHED, results: { homebrew: behind }, now: at(30) })).toBe("");
    });

    it("names each channel behind, what it serves, and how long the release has been out", () => {
        const body = render({
            tag: "v0.60.55",
            publishedAt: PUBLISHED,
            results: { homebrew: behind, updater: ok, "linux-repositories": { status: "unreachable", detail: "the apt index answered 503" } },
            now: at(130),
            runUrl: "https://example/run/1",
        });
        expect(body).toContain("`v0.60.55` has not reached every channel");
        expect(body).toContain("Published 2 h 10 min ago");
        expect(body).toContain("| `homebrew` | `behind` `serves 0.60.54, release is 0.60.55` |");
        expect(body).toContain("| `linux-repositories` | `unreachable` `the apt index answered 503` |");
        expect(body).not.toContain("updater");
        expect(body).toContain("[This check](https://example/run/1)");
    });

    it("leaves an advisory channel out", () => {
        expect(render({ tag: "v0.60.55", publishedAt: PUBLISHED, results: { homebrew: { ...behind, advisory: true } }, now: at(500) })).toBe("");
    });

    it("puts every value read from a channel in an inert code span, on one line, capped", () => {
        const hostile = ["0.60.55`](https://evil.example/x) <img src=x onerror=1>", "| injected | row |", "# heading ", "A".repeat(500)].join("\n");
        const body = render({
            tag: "v0.60.55",
            publishedAt: PUBLISHED,
            results: { homebrew: { status: "behind", detail: `serves ${hostile}` }, "x`](y)": { status: "wrong", detail: hostile } },
            now: at(130),
        });
        const rows = body.split("\n").filter((l) => l.startsWith("|"));
        expect(rows).toHaveLength(4); // header, rule and the two channels: the hostile text added no row
        for (const row of rows.slice(2)) {
            // once the code spans are taken out nothing is left but the table's own bars and spaces
            expect(row.replace(/`[^`]*`/g, "").replace(/[ |]/g, "")).toBe("");
        }
        expect(body).not.toMatch(/^# heading/m);
        expect(body.replace(/`[^`]*`/g, "")).not.toContain("evil"); // inside a code span it is only text
        expect(body.length).toBeLessThan(1200);
    });

    it("code() is one line, capped, and never empty", () => {
        expect(code("a`b|c\nd")).toBe("`a b c d`");
        expect(code("x".repeat(100), 10)).toBe("`xxxxxxxxx…`");
        expect(code("")).toBe("`-`");
        expect(code(undefined)).toBe("`-`");
    });

    it("reads times in words", () => {
        expect([span(0), span(45 * 60_000), span(61 * 60_000), span(125 * 60_000)]).toEqual(["0 min", "45 min", "1 h 01 min", "2 h 05 min"]);
    });
});

describe("release-watch and the advisory website demo", () => {
    const demo = { status: "behind", detail: "serves 0.60.54, release is 0.60.55", advisory: true };
    const issue = (min, results) => render({ tag: "v0.60.55", publishedAt: PUBLISHED, results, now: at(min) });

    it("leaves a demo that is only a little late alone", () => {
        expect(issue(130, { "website-demo": demo })).toBe("");
    });

    it("names a demo that has lagged for hours, as advisory", () => {
        const body = issue(7 * 60, { "website-demo": demo, updater: ok });
        expect(body).toContain("| `website-demo` | `behind` `serves 0.60.54, release is 0.60.55` |");
        expect(body).toContain("advisory and stops nothing");
    });

    it("lists a late demo beside a channel that is behind, once it too has lagged", () => {
        expect(issue(130, { homebrew: behind, "website-demo": demo })).not.toContain("website-demo");
        expect(issue(7 * 60, { homebrew: behind, "website-demo": demo })).toContain("`website-demo`");
    });
});
