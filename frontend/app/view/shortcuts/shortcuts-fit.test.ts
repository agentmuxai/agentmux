// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { fitGrid, MAX_TILE, MIN_TILE } from "./shortcuts-fit";

/** Whether the grid the fit describes lies inside the area: the contract that nothing scrolls. */
function inside(count: number, w: number, h: number): boolean {
    const { cols, tile, gap } = fitGrid(count, w, h);
    const rows = Math.ceil(count / cols);
    return cols * tile + (cols - 1) * gap <= w + 0.01 && rows * tile + (rows - 1) * gap <= h + 0.01;
}

describe("fitGrid", () => {
    it("puts every tile in the area, from a pane as wide as a few tiles to a very large one: no scrolling", () => {
        for (const count of [1, 3, 7, 12, 19, 30]) {
            for (const [w, h] of [[400, 300], [300, 400], [200, 160], [150, 120], [90, 70], [1200, 700], [2400, 1200], [120, 900], [900, 90]]) {
                // Where even the smallest tile does not fit, the grid clips instead (there is nothing to scroll): not asserted.
                if (fitGrid(count, w, h).tile > MIN_TILE) expect(inside(count, w, h), `${count} tiles in ${w}x${h}`).toBe(true);
            }
        }
    });

    it("shrinks the tiles with the area, and the gaps with the tiles", () => {
        const big = fitGrid(12, 800, 500);
        const small = fitGrid(12, 200, 130);
        const tiny = fitGrid(12, 110, 70);
        expect(small.tile).toBeLessThan(big.tile);
        expect(tiny.tile).toBeLessThan(small.tile);
        expect(small.gap).toBeLessThanOrEqual(big.gap);
        expect(tiny.gap).toBeLessThan(big.gap);
        expect(tiny.gap).toBeGreaterThanOrEqual(1);
    });

    it("does not make the tiles huge in a large pane", () => {
        expect(fitGrid(4, 2400, 1400).tile).toBe(MAX_TILE);
        expect(fitGrid(1, 2400, 1400).tile).toBe(MAX_TILE);
    });

    it("gives a wide area a wide grid and a tall one a tall grid, for tiles that are the same size", () => {
        const wide = fitGrid(6, 2400, 400);
        const tall = fitGrid(6, 400, 2400);
        expect(wide.cols).toBeGreaterThan(tall.cols);
    });

    it("answers for no tiles and for an area not measured yet", () => {
        expect(fitGrid(0, 300, 300).cols).toBe(1);
        const unmeasured = fitGrid(9, 0, 0);
        expect(unmeasured.cols).toBe(4);
        expect(unmeasured.tile).toBeGreaterThan(0);
        expect(fitGrid(2, 0, 0).cols).toBe(2);
    });
});
