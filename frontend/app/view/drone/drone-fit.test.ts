// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { boxBeyondEdges, boxOf, boxOutsideView, fitPad, fitViewFor, pointsBox, unionBox } from "./drone-fit";

const TILE = { width: 144, height: 76 };
const clamp = (z: number) => Math.min(2.5, Math.max(0.2, z));

describe("drone-fit", () => {
    it("keeps less air round a small canvas than a large one", () => {
        expect(fitPad(1000)).toBe(40);
        expect(fitPad(128)).toBeCloseTo(15.36);
    });

    it("boxes the tiles and says nothing for none", () => {
        expect(boxOf([], TILE)).toBeNull();
        expect(boxOf([{ x: 12, y: 12 }, { x: 204, y: 112 }], TILE)).toEqual({ minX: 12, minY: 12, maxX: 348, maxY: 188 });
    });

    it("fits a box inside the canvas, centred", () => {
        const box = boxOf([{ x: 0, y: 0 }, { x: 600, y: 300 }], TILE)!;
        const canvas = { w: 400, h: 300 };
        const view = fitViewFor(box, canvas, clamp);
        expect(boxOutsideView(box, view, canvas)).toBe(false);
        expect(view.x + ((box.minX + box.maxX) / 2) * view.zoom).toBeCloseTo(canvas.w / 2);
    });

    it("fits one 144 px column into a 168 px canvas whole", () => {
        const box = boxOf([{ x: 12, y: 12 }, { x: 12, y: 112 }], TILE)!;
        const canvas = { w: 168, h: 400 };
        expect(boxOutsideView(box, fitViewFor(box, canvas, clamp), canvas)).toBe(false);
    });

    it("says which vertical edges a box extends past (the continues fade)", () => {
        const box = { minX: 12, minY: 12, maxX: 156, maxY: 1375 };
        const canvas = { w: 161, h: 128 };
        // Fitted at the minimum zoom a tall one-column drawing still runs past the bottom.
        expect(boxBeyondEdges(box, { x: 0, y: 0, zoom: 0.2 }, canvas)).toEqual({ top: false, bottom: true });
        // Panned down a little: still past the bottom, top now inside.
        expect(boxBeyondEdges(box, { x: 0, y: 20, zoom: 0.2 }, canvas)).toEqual({ top: false, bottom: true });
        expect(boxBeyondEdges(box, { x: 0, y: -300, zoom: 0.2 }, canvas)).toEqual({ top: true, bottom: false });
        // Fitted whole: neither.
        expect(boxBeyondEdges(box, fitViewFor(box, { w: 161, h: 640 }, clamp), { w: 161, h: 640 })).toEqual({ top: false, bottom: false });
    });

    it("boxes bare points (an edge's gutter bends) and unions two boxes", () => {
        const gutter = pointsBox([
            { x: -46, y: 108 },
            { x: 598, y: 50 },
        ])!;
        expect(gutter).toEqual({ minX: -46, minY: 50, maxX: 598, maxY: 108 });
        const tiles = boxOf([{ x: 12, y: 12 }], TILE)!;
        expect(unionBox(tiles, gutter)).toEqual({ minX: -46, minY: 12, maxX: 598, maxY: 108 });
        expect(unionBox(null, gutter)).toEqual(gutter);
        expect(unionBox(tiles, null)).toEqual(tiles);
        expect(pointsBox([])).toBeNull();
        expect(unionBox(null, null)).toBeNull();
    });

    it("sees a tile past the right edge of an unfitted view", () => {
        const box = boxOf([{ x: 12, y: 12 }], TILE)!;
        expect(boxOutsideView(box, { x: 0, y: 0, zoom: 1 }, { w: 150, h: 200 })).toBe(true);
        expect(boxOutsideView(box, { x: 0, y: 0, zoom: 1 }, { w: 168, h: 200 })).toBe(false);
    });
});
