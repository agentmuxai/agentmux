// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { holeIn, intersect, paintBox, panelRect, snapOut, stripCss, toDevice, toLocal, type DeviceRect, type PanelAnchor } from "./anchor-rect";

const SCALES = [1, 1.25, 1.5, 1.75, 2, 3];
const ANCHORS: PanelAnchor[] = ["bottom-left", "bottom-right", "top-left", "top-right"];
const size = { w: 61, h: 21 };

describe("toDevice and snapOut", () => {
    it("rounds a CSS length to the nearest device px", () => {
        expect(toDevice(10.4, 1)).toBe(10);
        expect(toDevice(10.5, 1)).toBe(11);
        expect(toDevice(10, 1.25)).toBe(13);
    });

    it("floors the start and ceils the end", () => {
        expect(snapOut({ x: 10.2, y: 5.9, width: 20.2, height: 4.4 })).toEqual({ x: 10, y: 5, width: 21, height: 6 });
    });

    it("leaves a rectangle on the grid as it is", () => {
        expect(snapOut({ x: 3, y: 4, width: 5, height: 6 })).toEqual({ x: 3, y: 4, width: 5, height: 6 });
    });
});

describe("paintBox", () => {
    it("rounds each edge, not the size: the box the browser paints", () => {
        // x 10.4 + w 96.3 = 106.7: edges 10 and 107, so 97 wide (a ceil of the width would say 97 too, but not always).
        expect(paintBox({ x: 10.4, y: 5, width: 96.3, height: 20 }, 1)).toEqual({ x: 10, y: 5, width: 97, height: 20 });
        // x 10.6 + w 96.3 = 106.9: edges 11 and 107, so 96 wide; a rounded x with a ceiled width would say 97 and over-cut.
        expect(paintBox({ x: 10.6, y: 5, width: 96.3, height: 20 }, 1)).toEqual({ x: 11, y: 5, width: 96, height: 20 });
    });

    it("works in device px at a fractional scale", () => {
        // 150%: x 8.3 CSS = 12.45 dev, right edge 8.3 + 60.1 = 68.4 CSS = 102.6 dev.
        expect(paintBox({ x: 8.3, y: 100, width: 60.1, height: 21 }, 1.5)).toEqual({ x: 12, y: 150, width: 91, height: 32 });
    });

    it("is never negative in size for a flat rectangle", () => {
        expect(paintBox({ x: 1, y: 1, width: 0, height: 0 }, 2)).toEqual({ x: 2, y: 2, width: 0, height: 0 });
    });
});

describe("panelRect", () => {
    const frame: DeviceRect = { x: 100, y: 50, width: 800, height: 600 };

    it("puts the panel at its corner, the inset from both edges, at scale 1", () => {
        expect(panelRect(frame, "bottom-left", size, 8, 1)).toEqual({ x: 108, y: 621, width: 61, height: 21 });
        expect(panelRect(frame, "bottom-right", size, 8, 1)).toEqual({ x: 831, y: 621, width: 61, height: 21 });
        expect(panelRect(frame, "top-left", size, 8, 1)).toEqual({ x: 108, y: 58, width: 61, height: 21 });
        expect(panelRect(frame, "top-right", size, 8, 1)).toEqual({ x: 831, y: 58, width: 61, height: 21 });
    });

    it.each(ANCHORS.flatMap((a) => SCALES.map((s) => [a, s] as const)))("%s at scale %s: never smaller than the panel, on the grid, inside the frame", (anchor, dpr) => {
        const odd: DeviceRect = { x: 100.4, y: 50.6, width: 801.3, height: 599.7 };
        const box = panelRect(odd, anchor, size, 8, dpr);
        expect(box.width).toBeGreaterThanOrEqual(size.w * dpr);
        expect(box.height).toBeGreaterThanOrEqual(size.h * dpr);
        for (const v of [box.x, box.y, box.width, box.height]) expect(Number.isInteger(v)).toBe(true);
        expect(box.x).toBeGreaterThanOrEqual(Math.floor(odd.x));
        expect(box.y).toBeGreaterThanOrEqual(Math.floor(odd.y));
        expect(box.x + box.width).toBeLessThanOrEqual(Math.ceil(odd.x + odd.width));
        expect(box.y + box.height).toBeLessThanOrEqual(Math.ceil(odd.y + odd.height));
    });

    it("keeps the same distance from the corner at every scale (the inset is CSS px)", () => {
        for (const dpr of SCALES) {
            const box = panelRect({ x: 0, y: 0, width: 1000, height: 800 }, "bottom-left", size, 8, dpr);
            expect(Math.abs(box.x - 8 * dpr)).toBeLessThan(1);
            expect(Math.abs(1000 - 1000 + 800 - (box.y + box.height) - 8 * dpr)).toBeLessThan(1);
        }
    });
});

describe("intersect and holeIn", () => {
    const page: DeviceRect = { x: 0, y: 0, width: 400, height: 300 };

    it("is the overlap of two rectangles", () => {
        expect(intersect({ x: 10, y: 10, width: 50, height: 50 }, page)).toEqual({ x: 10, y: 10, width: 50, height: 50 });
        expect(intersect({ x: 380, y: 280, width: 50, height: 50 }, page)).toEqual({ x: 380, y: 280, width: 20, height: 20 });
    });

    it("the hole is the panel's box clipped to the page", () => {
        expect(holeIn({ x: 8, y: 271, width: 61, height: 21 }, page)).toEqual({ x: 8, y: 271, width: 61, height: 21 });
        // The page is shorter than the pane (a growing pane held at its start size): the box is clipped.
        expect(holeIn({ x: 8, y: 271, width: 61, height: 21 }, { x: 0, y: 0, width: 400, height: 280 })).toEqual({ x: 8, y: 271, width: 61, height: 9 });
    });

    it("a panel wholly outside the page gives no hole", () => {
        expect(holeIn({ x: 8, y: 400, width: 61, height: 21 }, page)).toBeNull();
        expect(holeIn({ x: 500, y: 10, width: 61, height: 21 }, page)).toBeNull();
    });

    it("a page with no area gives no hole", () => {
        expect(holeIn({ x: 0, y: 0, width: 10, height: 10 }, { x: 0, y: 0, width: 0, height: 100 })).toBeNull();
        expect(holeIn({ x: 0, y: 0, width: 10, height: 10 }, { x: 0, y: 0, width: -5, height: 100 })).toBeNull();
    });

    it("a panel larger than the page is clipped to the page", () => {
        expect(holeIn({ x: -20, y: -20, width: 600, height: 500 }, page)).toEqual(page);
    });

    it("touching edges are not an overlap", () => {
        expect(intersect({ x: 400, y: 0, width: 10, height: 10 }, page)).toBeNull();
    });
});

describe("toLocal", () => {
    it("is relative to the pane's corner", () => {
        expect(toLocal({ x: 108, y: 621, width: 61, height: 21 }, { x: 100, y: 50, width: 800, height: 600 })).toEqual({ x: 8, y: 571, width: 61, height: 21 });
    });
});

describe("stripCss", () => {
    it("is the panel's height plus its inset plus the clearance, for a bottom panel", () => {
        expect(stripCss("bottom-left", size, 8, 3)).toBe(32);
        expect(stripCss("bottom-right", { w: 10, h: 21.2 }, 8, 3)).toBe(33);
    });

    it("is nothing for a panel on the top edge", () => {
        expect(stripCss("top-left", size, 8, 3)).toBe(0);
    });
});
