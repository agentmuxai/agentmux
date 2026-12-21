// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { boxOf, boxOutsideView, fitPad, fitViewFor } from "./drone-fit";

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

    it("sees a tile past the right edge of an unfitted view", () => {
        const box = boxOf([{ x: 12, y: 12 }], TILE)!;
        expect(boxOutsideView(box, { x: 0, y: 0, zoom: 1 }, { w: 150, h: 200 })).toBe(true);
        expect(boxOutsideView(box, { x: 0, y: 0, zoom: 1 }, { w: 168, h: 200 })).toBe(false);
    });
});
