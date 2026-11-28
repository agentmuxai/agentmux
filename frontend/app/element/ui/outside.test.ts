// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/** Staged attribute changes: a frame switches a bounded number of roots, nearest first. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushStaged, STAGE_MAX_ROOTS, stageAttribute } from "./outside";

const roots = (n: number) =>
    Array.from({ length: n }, () => {
        const el = document.createElement("div");
        document.body.append(el);
        return el;
    });
const marked = (els: Element[]) => els.filter((el) => el.hasAttribute("data-guard")).length;

describe("stageAttribute", () => {
    let frames: Array<() => void>;
    beforeEach(() => {
        frames = [];
        vi.stubGlobal("requestAnimationFrame", (cb: () => void) => frames.push(cb));
        vi.stubGlobal("cancelAnimationFrame", () => {});
    });
    afterEach(() => {
        flushStaged();
        vi.unstubAllGlobals();
        document.body.replaceChildren();
    });

    it("switches no more than the bound per frame, however fast each setAttribute is", () => {
        const els = roots(STAGE_MAX_ROOTS * 3 + 1);
        stageAttribute(els, "data-guard", true);
        expect(marked(els)).toBe(STAGE_MAX_ROOTS);
        frames.shift()!();
        expect(marked(els)).toBe(STAGE_MAX_ROOTS * 2);
        frames.shift()!();
        frames.shift()!();
        expect(marked(els)).toBe(els.length);
    });

    it("switches the nearest roots first", () => {
        const els = roots(STAGE_MAX_ROOTS + 2);
        stageAttribute(els, "data-guard", true);
        expect(els.slice(0, STAGE_MAX_ROOTS).every((el) => el.hasAttribute("data-guard"))).toBe(true);
        expect(els[STAGE_MAX_ROOTS].hasAttribute("data-guard")).toBe(false);
    });

    it("lets a later call replace a change that has not been made yet", () => {
        const els = roots(STAGE_MAX_ROOTS + 1);
        stageAttribute(els, "data-guard", true);
        stageAttribute(els, "data-guard", false);
        flushStaged();
        expect(marked(els)).toBe(0);
    });
});
