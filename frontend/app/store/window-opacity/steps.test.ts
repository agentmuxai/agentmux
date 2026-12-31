// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { nearestStep } from "./steps";

describe("the opacity step a value ticks", () => {
    it.each([
        // A value between two steps takes the nearer one, and the more opaque of two equally near.
        [0.97, 0.98],
        [0.93, 0.94],
        [0.88, 0.9],
        [0.87, 0.85],
        // One saved when lower values were offered.
        [0.35, 0.5],
    ])("%s ticks %s", (value, step) => {
        expect(nearestStep(value)).toBe(step);
    });
});
