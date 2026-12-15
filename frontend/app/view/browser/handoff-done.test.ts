// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { handoffAnswer, handoffAnswerLine, handoffBaseline, handoffPageChanged } from "./handoff-done";

const base = handoffBaseline({ url: "https://a.example/login", title: "Sign in" }, 10_000);

describe("the hand-off's evidence that something happened", () => {
    it("sees nothing while the address and title are as they were", () => {
        expect(handoffPageChanged(base, { url: "https://a.example/login", title: "Sign in" })).toBe(false);
    });

    it("sees a change of address or of title", () => {
        expect(handoffPageChanged(base, { url: "https://a.example/home", title: "Sign in" })).toBe(true);
        expect(handoffPageChanged(base, { url: "https://a.example/login", title: "Verify" })).toBe(true);
    });

    it("does not count the real title arriving after the card, or a title not loaded yet, as the person doing anything", () => {
        const early = handoffBaseline({ url: "https://a.example/login", title: "" }, 10_000);
        expect(handoffPageChanged(early, { url: "https://a.example/login", title: "Sign in" })).toBe(false);
        expect(handoffPageChanged(base, { url: "https://a.example/login", title: "" })).toBe(false);
        expect(handoffPageChanged(early, { url: "https://a.example/home", title: "Home" })).toBe(true);
    });
});

describe("how Done was given", () => {
    it("counts whole seconds since the card appeared, never negative", () => {
        expect(handoffAnswer(base, true, 14_400).seconds).toBe(4);
        expect(handoffAnswer(base, false, 9_000).seconds).toBe(0);
    });

    it("writes one line that tells a real hand-off from a reflex click", () => {
        expect(handoffAnswerLine("a1", { seconds: 2, changed: false })).toBe("[browser-handoff] a1 pressed Done after 2 s; page unchanged, confirmed");
        expect(handoffAnswerLine("a1", { seconds: 31, changed: true })).toBe("[browser-handoff] a1 pressed Done after 31 s; page changed");
    });
});
