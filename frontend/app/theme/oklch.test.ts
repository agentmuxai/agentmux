// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    hexToRgb,
    hslToRgb,
    oklchHueOfHex,
    oklchHueOfSrgb,
    oklchOfHex,
    oklchToHex,
    srgbToLinear,
} from "./oklch";

describe("oklch", () => {
    describe("srgbToLinear", () => {
        it("converts values below or equal to 0.04045 linearly", () => {
            expect(srgbToLinear(0)).toBe(0);
            expect(srgbToLinear(0.04045)).toBeCloseTo(0.04045 / 12.92, 6);
            expect(srgbToLinear(0.02)).toBeCloseTo(0.02 / 12.92, 6);
        });

        it("converts values above 0.04045 using exponential curve", () => {
            expect(srgbToLinear(1.0)).toBeCloseTo(1.0, 6);
            expect(srgbToLinear(0.5)).toBeCloseTo(((0.5 + 0.055) / 1.055) ** 2.4, 6);
            expect(srgbToLinear(0.04046)).toBeCloseTo(((0.04046 + 0.055) / 1.055) ** 2.4, 6);
        });
    });

    describe("oklchHueOfSrgb", () => {
        it("calculates known hues for pure sRGB primaries", () => {
            expect(oklchHueOfSrgb([1, 0, 0])).toBeCloseTo(29.23, 1);
            expect(oklchHueOfSrgb([0, 1, 0])).toBeCloseTo(142.5, 1);
            expect(oklchHueOfSrgb([0, 0, 1])).toBeCloseTo(264.05, 1);
        });

        it("returns zero hue for black (0, 0, 0)", () => {
            expect(oklchHueOfSrgb([0, 0, 0])).toBe(0);
        });

        it("wraps negative angles to positive degrees", () => {
            const hue = oklchHueOfSrgb([1, 0, 1]);
            expect(hue).toBeGreaterThanOrEqual(0);
            expect(hue).toBeLessThan(360);
            expect(hue).toBeCloseTo(328.36, 1);
        });
    });

    describe("hexToRgb", () => {
        it("parses 6-digit hex with optional hash and case insensitivity", () => {
            expect(hexToRgb("#ff0000")).toEqual([1, 0, 0]);
            expect(hexToRgb("00ff00")).toEqual([0, 1, 0]);
            expect(hexToRgb("#0000FF")).toEqual([0, 0, 1]);
            expect(hexToRgb(" #ffffff ")).toEqual([1, 1, 1]);
            expect(hexToRgb("#000000")).toEqual([0, 0, 0]);
        });

        it("returns undefined for invalid hex strings", () => {
            expect(hexToRgb("")).toBeUndefined();
            expect(hexToRgb("#fff")).toBeUndefined();
            expect(hexToRgb("#12345")).toBeUndefined();
            expect(hexToRgb("#1234567")).toBeUndefined();
            expect(hexToRgb("invalid")).toBeUndefined();
            expect(hexToRgb("#zzzzzz")).toBeUndefined();
        });
    });

    describe("oklchOfHex", () => {
        it("returns oklch representation for valid hex colours", () => {
            const black = oklchOfHex("#000000");
            expect(black).toBeDefined();
            expect(black?.l).toBeCloseTo(0, 4);
            expect(black?.c).toBeCloseTo(0, 4);
            expect(black?.h).toBe(0);

            const white = oklchOfHex("#ffffff");
            expect(white).toBeDefined();
            expect(white?.l).toBeCloseTo(1, 4);
            expect(white?.c).toBeCloseTo(0, 4);

            const red = oklchOfHex("#ff0000");
            expect(red).toBeDefined();
            expect(red?.l).toBeCloseTo(0.628, 2);
            expect(red?.c).toBeCloseTo(0.258, 2);
            expect(red?.h).toBeCloseTo(29.23, 1);

            const magenta = oklchOfHex("#ff00ff");
            expect(magenta).toBeDefined();
            expect(magenta?.h).toBeCloseTo(328.36, 1);
            expect(magenta?.l).toBeCloseTo(0.702, 2);
            expect(magenta?.c).toBeCloseTo(0.322, 2);
        });

        it("returns undefined for invalid hex input", () => {
            expect(oklchOfHex("not-a-hex")).toBeUndefined();
            expect(oklchOfHex("#123")).toBeUndefined();
        });
    });

    describe("oklchToHex", () => {
        it("converts in-gamut values to hex", () => {
            expect(oklchToHex(0, 0, 0)).toBe("#000000");
            expect(oklchToHex(1, 0, 0)).toBe("#ffffff");
        });

        it("clamps out-of-gamut chroma via binary search while preserving lightness and hue", () => {
            const targetL = 0.7;
            const targetC = 0.5;
            const targetH = 145;
            const hex = oklchToHex(targetL, targetC, targetH);
            expect(hex).toMatch(/^#[0-9a-f]{6}$/i);
            const clamped = oklchOfHex(hex);
            expect(clamped).toBeDefined();
            expect(clamped!.l).toBeCloseTo(targetL, 1);
            expect(clamped!.h).toBeCloseTo(targetH, 1);
            expect(clamped!.c).toBeLessThan(targetC);
            expect(clamped!.c).toBeGreaterThan(0.1);
        });

        it("round-trips hex to OKLCH and back to the same hex", () => {
            const hexes = [
                "#ff0000",
                "#00ff00",
                "#0000ff",
                "#ffff00",
                "#00ffff",
                "#ff00ff",
                "#336699",
                "#123456",
            ];
            for (const hex of hexes) {
                const o = oklchOfHex(hex);
                expect(o).toBeDefined();
                const back = oklchToHex(o!.l, o!.c, o!.h);
                expect(back.toLowerCase()).toBe(hex.toLowerCase());
            }
        });
    });

    describe("hslToRgb", () => {
        it("converts pure primary and secondary hues at 100% saturation and 50% lightness", () => {
            expect(hslToRgb(0, 100, 50)).toEqual([1, 0, 0]);
            expect(hslToRgb(60, 100, 50)).toEqual([1, 1, 0]);
            expect(hslToRgb(120, 100, 50)).toEqual([0, 1, 0]);
            expect(hslToRgb(180, 100, 50)).toEqual([0, 1, 1]);
            expect(hslToRgb(240, 100, 50)).toEqual([0, 0, 1]);
            expect(hslToRgb(300, 100, 50)).toEqual([1, 0, 1]);
        });

        it("handles black and white extremes regardless of hue", () => {
            expect(hslToRgb(0, 0, 0)).toEqual([0, 0, 0]);
            expect(hslToRgb(180, 50, 0)).toEqual([0, 0, 0]);
            expect(hslToRgb(0, 0, 100)).toEqual([1, 1, 1]);
            expect(hslToRgb(200, 50, 100)).toEqual([1, 1, 1]);
        });
    });

    describe("oklchHueOfHex", () => {
        it("returns hue for valid hex", () => {
            const redHue = oklchHueOfHex("#ff0000");
            expect(redHue).toBeDefined();
            expect(redHue).toBeCloseTo(29.23, 1);
        });

        it("returns undefined for invalid hex", () => {
            expect(oklchHueOfHex("invalid")).toBeUndefined();
        });
    });
});
