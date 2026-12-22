// @vitest-environment node
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// busy.js, what an `idle` wait asks the page: run as the same text the host sends, on plain objects standing in
// for the page (jsdom has no layout, so boxes and styles are given).
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "busy.js"), "utf8");

// A page whose `marks` are the elements it holds; `ariaBusy` says whether a region is marked aria-busy.
function busy({ ariaBusy = false, marks = [] } = {}) {
    const run = new Function("document", "getComputedStyle", `return (${src});`);
    const document = {
        querySelector: sel => (sel === '[aria-busy="true"]' && ariaBusy ? {} : null),
        querySelectorAll: () => marks.map(m => mark(m)),
    };
    return run(document, e => e.style);
}

// An element: its tag, role value, a box (or none), how it is hidden.
function mark({ tag = "div", value = null, now = null, box = true, hiddenBy = false, style = {} }) {
    const e = {
        tagName: tag.toUpperCase(),
        closest: () => (hiddenBy ? {} : null),
        getClientRects: () => (box ? [{}] : []),
        getBoundingClientRect: () => (box ? { width: 40, height: 4 } : { width: 0, height: 0 }),
        hasAttribute: k => k === "value" && value !== null,
        getAttribute: k => (k === "aria-valuenow" ? now : null),
        style: { visibility: "visible", display: "block", opacity: "1", ...style },
    };
    return e;
}

describe("busy: does the page say it is still working?", () => {
    it("is not busy on a page with no mark at all", () => {
        expect(busy()).toBe(false);
    });

    it("is busy while a region is aria-busy", () => {
        expect(busy({ ariaBusy: true })).toBe(true);
    });

    it("is busy while a progress bar with no value is showing", () => {
        expect(busy({ marks: [{ tag: "div" }] })).toBe(true);
        expect(busy({ marks: [{ tag: "progress" }] })).toBe(true);
    });

    it("is not busy for a bar that gives its value: it may stay on the page for good", () => {
        expect(busy({ marks: [{ tag: "div", now: "40" }] })).toBe(false);
        expect(busy({ marks: [{ tag: "progress", value: "0.4" }] })).toBe(false);
    });

    it("is not busy for a mark nobody can see", () => {
        expect(busy({ marks: [{ box: false }] })).toBe(false);
        expect(busy({ marks: [{ hiddenBy: true }] })).toBe(false);
        expect(busy({ marks: [{ style: { visibility: "hidden" } }] })).toBe(false);
        expect(busy({ marks: [{ style: { display: "none" } }] })).toBe(false);
        expect(busy({ marks: [{ style: { opacity: "0" } }] })).toBe(false);
    });

    it("is busy when one mark of several is showing", () => {
        expect(busy({ marks: [{ box: false }, { now: "100" }, {}] })).toBe(true);
    });
});
