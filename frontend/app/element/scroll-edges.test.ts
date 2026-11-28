// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { fadeGivesWay } from "./scroll-edges";

describe("fadeGivesWay", () => {
    it("is true when the item is wider than the room between the two fades", () => {
        expect(fadeGivesWay(96, 76)).toBe(true); // 96 - 56 = 40
        expect(fadeGivesWay(131, 76)).toBe(true); // 75 of room
    });

    it("is false when the item fits between the fades", () => {
        expect(fadeGivesWay(132, 76)).toBe(false);
        expect(fadeGivesWay(400, 76)).toBe(false);
    });

    it("is false when nothing is measured (a hidden strip, no selected tab)", () => {
        expect(fadeGivesWay(0, 0)).toBe(false);
        expect(fadeGivesWay(96, 0)).toBe(false);
        expect(fadeGivesWay(0, 76)).toBe(false);
    });

    it("takes the fade width", () => {
        expect(fadeGivesWay(96, 76, 10)).toBe(false);
        expect(fadeGivesWay(96, 77, 10)).toBe(true);
    });
});
