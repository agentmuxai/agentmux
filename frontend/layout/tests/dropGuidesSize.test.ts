// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How big a pane's drop guides are for a tall pane: the share of its height, not of its thin width, so a tall thin
 * pane is not given small guides for its narrow side. The spots still stand inside the pane (three side by side on
 * each axis), which caps them at what fits across it; a pane small in both extents keeps small guides.
 */

import { describe, expect, it } from "vitest";
import { guideSpots } from "../lib/dropGuides";
import { DropDirection } from "../lib/types";

const options = [DropDirection.Center, DropDirection.Top, DropDirection.Right, DropDirection.Bottom, DropDirection.Left].map((direction) => ({
    direction,
}));

/** The spots over a lone pane of this size (all spots of a compass are the same size). */
function spotsOver(width: number, height: number) {
    const rect = { left: 0, top: 0, width, height };
    return { rect, spots: guideSpots(rect, "a", options, [{ id: "a", rect }]) };
}
const spotWidth = (width: number, height: number): number => spotsOver(width, height).spots[0].width;

describe("guide size of a tall pane follows its height", () => {
    it("a tall thin pane's guides are larger than those of a square pane as wide as it is", () => {
        expect(spotWidth(400, 1200)).toBeGreaterThan(spotWidth(400, 400));
        expect(spotWidth(260, 900)).toBeGreaterThan(spotWidth(260, 260));
    });

    it("they grow with the height, up to what fits across the pane", () => {
        expect(spotWidth(400, 600)).toBeLessThanOrEqual(spotWidth(400, 1200));
        // Past the width's room they stop: a taller pane of the same width does not widen them.
        expect(spotWidth(400, 1600)).toBe(spotWidth(400, 1200));
    });

    it("small guides stay for a pane that is small in both extents", () => {
        expect(spotWidth(220, 240)).toBeLessThan(spotWidth(400, 1200));
        expect(spotWidth(90, 100)).toBeLessThan(spotWidth(220, 240));
    });

    it("a spot never leaves the pane: the narrow side still caps it", () => {
        for (const [width, height] of [[150, 1400], [260, 900], [400, 1200]]) {
            const { rect, spots } = spotsOver(width, height);
            for (const s of spots) {
                expect(s.x - s.width / 2).toBeGreaterThanOrEqual(0);
                expect(s.x + s.width / 2).toBeLessThanOrEqual(rect.width);
            }
        }
    });
});
