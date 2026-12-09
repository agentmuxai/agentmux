// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { accumulateStats } from "./reducer-helpers";

describe("the session's cost total", () => {
    // srv takes the CLI's estimate out of a local-model agent's result frames, so no cost arrives:
    // the panel then shows a dash rather than a price.
    it("stays unset while no turn reports a cost", () => {
        const one = accumulateStats(null, { num_turns: 1 });
        expect(accumulateStats(one, { num_turns: 1 })?.cost_usd).toBeUndefined();
    });

    it("adds the costs that are reported, and keeps them through a turn without one", () => {
        const one = accumulateStats(null, { cost_usd: 0.25 });
        const two = accumulateStats(one, { num_turns: 1 });
        expect(accumulateStats(two, { cost_usd: 0.5 })?.cost_usd).toBe(0.75);
    });
});
