// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { windowRangeOf, type LayoutView, type RowPosition } from "../../../store/agent-pane-layout/reducer";
import { initialState } from "../../../store/agent-pane-layout/types";
import { SKELETON_MAX_ROWS, skeletonRows } from "./skeleton-band";

const rowsOf = (n: number, height = 100): RowPosition[] =>
    Array.from({ length: n }, (_, i) => ({ nodeId: `n${i}`, index: i, start: i * (height + 4), height, end: i * (height + 4) + height }));

const view = (rows: RowPosition[], startIndex: number, endIndex: number): LayoutView =>
    ({ rows, totalSize: 0, window: { startIndex, endIndex }, scrollMarginPx: 0 }) as unknown as LayoutView;

describe("skeletonRows", () => {
    it("is the rows within the band either side of the window, and none of the window's own", () => {
        const rows = rowsOf(100);
        const got = skeletonRows(view(rows, 40, 45), 520).map((r) => r.index);
        // 520 px is five rows of 104 px past each edge.
        expect(got.sort((a, b) => a - b)).toEqual([35, 36, 37, 38, 39, 46, 47, 48, 49, 50]);
    });

    it("stops at the ends of the document", () => {
        const rows = rowsOf(10);
        const got = skeletonRows(view(rows, 0, 3), 10_000).map((r) => r.index);
        expect(got.sort((a, b) => a - b)).toEqual([4, 5, 6, 7, 8, 9]);
    });

    it("is empty with no layout, an empty window, or no rows", () => {
        expect(skeletonRows(undefined)).toEqual([]);
        expect(skeletonRows(view(rowsOf(5), 3, 2))).toEqual([]);
        expect(skeletonRows(view([], 0, -1))).toEqual([]);
    });

    it("never draws more than the cap, however small the rows", () => {
        const rows = rowsOf(2000, 4);
        expect(skeletonRows(view(rows, 1000, 1010), 100_000).length).toBeLessThanOrEqual(SKELETON_MAX_ROWS);
    });

    it("with the window's overscan, covers a viewport that grew by more than the overscan (the composer emptying on a send)", () => {
        // The overscan is a few hundred px; a larger composer than that empties on a send. What the window has not
        // reached yet is a placeholder of the row's own height, not a hole, until the next frame mounts the row.
        const rows = rowsOf(200, 20);
        const s = initialState();
        const bottom = rows[199].end;
        const w = windowRangeOf(rows, bottom - 800, 800, s.overscan, s.overscanPx);
        const band = new Set(skeletonRows(view(rows, w.startIndex, w.endIndex)).map((r) => r.index));
        const grownTop = bottom - 800 - 450; // 450 px taller viewport: the scroll position clamps down by 450
        for (const r of rows) {
            if (r.end > grownTop && r.start < bottom - 800) {
                expect(r.index >= w.startIndex || band.has(r.index)).toBe(true);
            }
        }
    });
});
