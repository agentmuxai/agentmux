// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { projectUnavailable } from "./unavailable-projection";
import type { AgentUnavailable } from "@/app/store/agent-unavailable";

const NOW = 1_700_000_000_000;

describe("projectUnavailable", () => {
    it("says a signed-out agent the same way everywhere", () => {
        const p = projectUnavailable({ reason: "signed_out" }, NOW);
        expect(p.chip).toBe("Signed out");
        expect(p.line).toBe("Needs sign-in");
        expect(p.tooltip).toContain("refused this agent's sign-in");
        expect(p.tone).toBe("error");
    });

    it("says a rejected key is to be replaced, not signed in to", () => {
        const p = projectUnavailable({ reason: "signed_out", key: "Anthropic" }, NOW);
        expect(p.chip).toBe("Key rejected");
        expect(p.line).toBe("Replace the key");
        expect(p.tooltip).toContain("The Anthropic API key was rejected");
        expect(p.tone).toBe("error");
    });

    it("says an agent not signed in without claiming sign-in was refused", () => {
        const p = projectUnavailable({ reason: "signed_out", notSignedIn: true }, NOW);
        expect(p.chip).toBe("Signed out");
        expect(p.line).toBe("Needs sign-in");
        expect(p.tooltip).toBe("This agent isn't signed in, so it can't take a turn until you sign in.");
        expect(p.tooltip).not.toContain("refused");
        expect(p.tone).toBe("error");
    });

    it("says a route out of credits in its own words, not as a plan's quota", () => {
        const p = projectUnavailable({ reason: "limited", routeCredits: true }, NOW);
        expect(p.chip).toBe("Route out of credits");
        expect(p.line).toBe("Route out of credits");
        expect(p.tooltip).toContain("route this agent runs on has no credits");
        expect(p.tone).toBe("warn");
    });

    it("says a provider-busy hold in its own words, not as a plan's quota", () => {
        const resets = NOW + 3 * 3_600_000;
        const p = projectUnavailable({ reason: "limited", providerBusy: true, resetsAtMs: resets }, NOW);
        expect(p.chip).toContain("Provider busy · until");
        expect(p.line).toContain("Provider busy until");
        expect(p.tooltip).toContain("provider stayed busy through every retry");
        expect(p.tooltip).toContain("in 3 h");
        expect(p.tone).toBe("warn");
        const noReset = projectUnavailable({ reason: "limited", providerBusy: true }, NOW);
        expect(noReset.chip).toBe("Provider busy");
        expect(noReset.line).toBe("Provider busy");
    });

    it("names the reset in the chip and the line, and the window in the tooltip", () => {
        const resets = NOW + 3 * 3_600_000;
        const p = projectUnavailable({ reason: "limited", resetsAtMs: resets, limitWindow: "five_hour" }, NOW);
        expect(p.chip).toContain("Out of quota · until");
        expect(p.line).toContain("Out of quota until");
        expect(p.tooltip).toContain("5-hour limit");
        expect(p.tooltip).toContain("in 3 h");
        expect(p.tone).toBe("warn");
    });

    it("copes with no reset, and says the window without printing the code", () => {
        const p = projectUnavailable({ reason: "limited", limitWindow: "seven_day" }, NOW);
        expect(p.chip).toBe("Out of quota");
        expect(p.line).toBe("Out of quota");
        expect(p.tooltip).toContain("weekly limit");
        expect(p.tooltip).not.toContain("seven_day");
    });
});
