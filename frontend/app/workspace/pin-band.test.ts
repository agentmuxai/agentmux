// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { bandLayout, isPinned, nearestEdge, pinBandOf, sizeFor } from "./pin-band";

const pin = (blockid: string, edge: PinEdge, size: number, order = 0) => ({ blockid, edge, size, order });
const area = { left: 0, top: 0, width: 1000, height: 600 };

describe("pinBandOf", () => {
    it("is null with nothing pinned or no shelf", () => {
        expect(pinBandOf(null)).toBeNull();
        expect(pinBandOf({ pinshelftabid: "s", pins: [] })).toBeNull();
        expect(pinBandOf({ pinshelftabid: "", pins: [pin("a", "left", 0.3)] })).toBeNull();
    });

    it("takes the edge and size from the pins, panes in order", () => {
        const band = pinBandOf({ pinshelftabid: "s", pins: [pin("b", "left", 0.3, 1), pin("a", "left", 0.3, 0)] });
        expect(band).toEqual({ shelfTabId: "s", edge: "left", size: 0.3, blockIds: ["a", "b"] });
    });
});

describe("isPinned", () => {
    it("reads the pin list", () => {
        const ws = { pins: [pin("a", "top", 0.2)] };
        expect(isPinned(ws, "a")).toBe(true);
        expect(isPinned(ws, "b")).toBe(false);
        expect(isPinned(undefined, "a")).toBe(false);
    });

    it("counts another tab of a pinned pane's stack, which has no pin of its own", () => {
        const ws = { pins: [pin("a", "top", 0.2)] };
        expect(isPinned(ws, "b", ["a", "b"])).toBe(true);
        expect(isPinned(ws, "c", ["a", "b"])).toBe(false);
    });
});

describe("nearestEdge", () => {
    it("is the edge the pane sits closest to", () => {
        expect(nearestEdge({ left: 0, top: 0, width: 400, height: 600 }, area)).toBe("left");
        expect(nearestEdge({ left: 600, top: 0, width: 400, height: 600 }, area)).toBe("right");
        expect(nearestEdge({ left: 0, top: 0, width: 1000, height: 200 }, area)).toBe("top");
        expect(nearestEdge({ left: 0, top: 400, width: 1000, height: 200 }, area)).toBe("bottom");
        expect(nearestEdge({ left: 100, top: 400, width: 800, height: 200 }, area)).toBe("bottom");
        expect(nearestEdge({ left: 100, top: 0, width: 800, height: 200 }, area)).toBe("top");
    });

    it("sees a column or a row that is a few pixels short of the area (the pane box is inside the area)", () => {
        const a = { left: 0, top: 0, width: 1161, height: 694 };
        expect(nearestEdge({ left: 1, top: 1, width: 384, height: 691 }, a)).toBe("left");
        expect(nearestEdge({ left: 776, top: 1, width: 384, height: 691 }, a)).toBe("right");
        expect(nearestEdge({ left: 1, top: 1, width: 1158, height: 196 }, a)).toBe("top");
        expect(nearestEdge({ left: 1, top: 497, width: 1158, height: 196 }, a)).toBe("bottom");
    });

    it("breaks a tie toward the left", () => {
        expect(nearestEdge({ left: 0, top: 0, width: 1000, height: 600 }, area)).toBe("left");
    });
});

describe("sizeFor", () => {
    it("keeps the pane's own width or height, within the limits", () => {
        expect(sizeFor("left", { left: 0, top: 0, width: 300, height: 600 }, area)).toBeCloseTo(0.3);
        expect(sizeFor("top", { left: 0, top: 0, width: 1000, height: 150 }, area)).toBeCloseTo(0.25);
        expect(sizeFor("left", { left: 0, top: 0, width: 1000, height: 600 }, area)).toBe(0.5);
        expect(sizeFor("left", { left: 0, top: 0, width: 20, height: 600 }, area)).toBe(0.1);
        expect(sizeFor("left", area, { left: 0, top: 0, width: 0, height: 0 })).toBe(0.3);
    });
});

describe("bandLayout", () => {
    it("puts a left or top band first and a right or bottom band last", () => {
        expect(bandLayout("left", 0.3)).toEqual({ direction: "row", band: { width: "30.000%", "flex-shrink": "0", order: "-1" } });
        expect(bandLayout("right", 0.25).band.order).toBe("1");
        const top = bandLayout("top", 0.2);
        expect(top.direction).toBe("column");
        expect(top.band.height).toBe("20.000%");
        expect(bandLayout("bottom", 0.2).band.order).toBe("1");
    });
});
