// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { effectivePx, fitsMeasure, floorToHundredth, labelOf, overflowFree, searchFit, type Measure } from "./zoom-fit-core";

/** A pane that is clean at `limit` or below: `limit` is the largest clean zoom. */
const cleanUpTo = (limit: number) => (z: number) => z <= limit + 1e-9;

describe("searchFit", () => {
    it("finds the largest clean zoom between the floor and the ceiling", () => {
        for (const limit of [0.5, 0.51, 0.83, 0.99, 1.37]) {
            const r = searchFit({ ceiling: 1.5, floor: 0.5, clean: cleanUpTo(limit) });
            expect(r.value).toBe(limit);
        }
    });

    it("keeps the pane where it is when it is clean at the ceiling, with one measure", () => {
        const r = searchFit({ ceiling: 1, floor: 0.5, clean: () => true });
        expect(r).toEqual({ value: 1, measures: 1 });
    });

    it("says there is none when even the floor is not clean", () => {
        expect(searchFit({ ceiling: 1, floor: 0.5, clean: () => false }).value).toBeNull();
        expect(searchFit({ ceiling: 0.5, floor: 0.5, clean: () => false }).value).toBeNull();
    });

    it("takes the ceiling equal to the floor", () => {
        expect(searchFit({ ceiling: 0.5, floor: 0.5, clean: () => true }).value).toBe(0.5);
    });

    it("refuses a ceiling below the floor", () => {
        expect(searchFit({ ceiling: 0.4, floor: 0.5, clean: () => true }).value).toBeNull();
    });

    it("measures about a dozen times at most, not once per hundredth", () => {
        const r = searchFit({ ceiling: 2, floor: 0.5, clean: cleanUpTo(0.83) });
        expect(r.measures).toBeLessThanOrEqual(12);
    });

    it("settles a pane that is clean again just above the first level that was not", () => {
        // Clean up to 0.80, not at 0.81, clean again at 0.82 (a minimum width), not above.
        const clean = (z: number) => z <= 0.8 + 1e-9 || Math.abs(z - 0.82) < 1e-9;
        const r = searchFit({ ceiling: 1, floor: 0.5, clean });
        expect([0.8, 0.82]).toContain(r.value);
    });
});

describe("the text floor is not part of the search", () => {
    // 12px text; the content has room at 0.85 and below; at 0.5 the text is 6px, under a floor of 8.
    const measureAt = (z: number): Measure => ({
        clipped: z > 0.85 ? [{ label: "a", kind: "ellipsis", visible_px: 1, needed_px: 2 }] : [],
        out_of_view: [],
        smallest_text: { label: "t", css_px: 12, effective_px: Math.round(12 * z * 100) / 100, below_floor: 12 * z < 8 },
    });

    it("finds 0.85 on overflow alone, where a search on the whole verdict gives up at the floor", () => {
        expect(searchFit({ ceiling: 1, floor: 0.5, clean: (z) => overflowFree(measureAt(z)) }).value).toBe(0.85);
        expect(searchFit({ ceiling: 1, floor: 0.5, clean: (z) => fitsMeasure(measureAt(z)) }).value).toBeNull();
        expect(fitsMeasure(measureAt(0.85))).toBe(true);
    });

    it("reads the floor at the zoom found: when that is under the floor, no zoom is both", () => {
        const at = searchFit({ ceiling: 1, floor: 0.5, clean: (z) => overflowFree({ ...measureAt(z), clipped: z > 0.6 ? measureAt(1).clipped : [] }) }).value!;
        expect(at).toBe(0.6);
        expect(measureAt(at).smallest_text?.below_floor).toBe(true);
    });
});

describe("floorToHundredth", () => {
    it("goes down, never up, so a fit never makes a pane larger", () => {
        expect(floorToHundredth(0.835)).toBe(0.83);
        expect(floorToHundredth(0.839)).toBe(0.83);
        expect(floorToHundredth(1)).toBe(1);
        expect(floorToHundredth(0.83)).toBe(0.83);
        expect(floorToHundredth(1.1)).toBe(1.1);
        expect(floorToHundredth(0.29 + 0.01 * 0)).toBe(0.29);
    });
});

describe("labelOf", () => {
    it("prefers the accessible name, then visible text cut at 60, then the tag", () => {
        expect(labelOf({ ariaLabel: " Backlog ", text: "x", tag: "DIV" })).toBe("Backlog");
        expect(labelOf({ text: "  In   review \n", tag: "DIV" })).toBe("In review");
        expect(labelOf({ text: "a".repeat(80), tag: "DIV" })).toHaveLength(60);
        expect(labelOf({ text: "", tag: "SPAN", view: "kanban" })).toBe("<span> in kanban");
        expect(labelOf({ tag: "DIV" })).toBe("<div>");
    });
});

describe("effectivePx", () => {
    it("is the computed size times the scale the laid-out box shows", () => {
        expect(effectivePx(10, 83, 100)).toBe(8.3);
        expect(effectivePx(10, 0, 0)).toBe(10);
        expect(effectivePx(12, 100, 100)).toBe(12);
    });
});

describe("fitsMeasure", () => {
    it("is clean only when nothing is cut, out of view or under the floor", () => {
        expect(fitsMeasure({ clipped: [], out_of_view: [] })).toBe(true);
        expect(fitsMeasure({ clipped: [{ label: "a", kind: "ellipsis", visible_px: 1, needed_px: 2 }], out_of_view: [] })).toBe(false);
        expect(fitsMeasure({ clipped: [], out_of_view: [{ label: "a", kind: "column", axis: "x", hidden_px: 5, hidden_fraction: 0.1 }] })).toBe(false);
        expect(fitsMeasure({ clipped: [], out_of_view: [], smallest_text: { label: "a", css_px: 10, effective_px: 7, below_floor: true } })).toBe(false);
        expect(fitsMeasure({ clipped: [], out_of_view: [], smallest_text: { label: "a", css_px: 10, effective_px: 9, below_floor: false } })).toBe(true);
    });
});
