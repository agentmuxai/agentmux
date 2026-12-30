// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { chipText, chipTitle } from "./account-chip-text";

const whole = (email: string) => email;

describe("the account chip of a rejected key", () => {
    const props = { authStatus: "unauthenticated" as const, providerId: "claude", keyRejected: { name: "Demo key", service: "Anthropic" } };

    it("names the key and says it was rejected", () => {
        expect(chipText(props, whole)).toBe("Demo key · Rejected");
        expect(chipTitle(props)).toContain("The Anthropic API key was rejected");
    });

    it("leaves a signed-out sign-in as it was", () => {
        expect(chipText({ authStatus: "unauthenticated", providerId: "claude" }, whole)).toBe("Not logged in");
    });
});
