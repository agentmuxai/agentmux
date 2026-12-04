// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { render, span } from "./release-watch.mjs";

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
        const body = render({ tag: "v0.60.55", publishedAt: PUBLISHED, results: { homebrew: behind, updater: ok, "linux-repositories": { status: "unreachable", detail: "the apt index answered 503" } }, now: at(130), runUrl: "https://example/run/1" });
        expect(body).toContain("v0.60.55 has not reached every channel");
        expect(body).toContain("Published 2 h 10 min ago");
        expect(body).toContain("| homebrew | behind: serves 0.60.54, release is 0.60.55 |");
        expect(body).toContain("| linux-repositories | unreachable: the apt index answered 503 |");
        expect(body).not.toContain("updater");
        expect(body).toContain("[This check](https://example/run/1)");
    });

    it("leaves an advisory channel out", () => {
        expect(render({ tag: "v0.60.55", publishedAt: PUBLISHED, results: { homebrew: { ...behind, advisory: true } }, now: at(500) })).toBe("");
    });

    it("keeps a pipe in a detail from breaking the table, and reads times in words", () => {
        expect(render({ tag: "v1.0.0", publishedAt: PUBLISHED, results: { x: { status: "wrong", detail: "a | b" } }, now: at(61) })).toContain("wrong: a / b");
        expect([span(0), span(45 * 60_000), span(61 * 60_000), span(125 * 60_000)]).toEqual(["0 min", "45 min", "1 h 01 min", "2 h 05 min"]);
    });
});
