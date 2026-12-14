// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { isSignInError } from "./sign-in-error";

describe("isSignInError", () => {
    it("takes 401 and 403 for a sign-in error", () => {
        expect(isSignInError({ code: 401, message: "Invalid authentication credentials" })).toBe(true);
        expect(isSignInError({ code: 403, message: "Forbidden" })).toBe(true);
        expect(isSignInError({ code: 401 })).toBe(true);
    });

    it("does not take a refusal that names a limit, a quota or a plan, whatever its status", () => {
        for (const message of [
            "Individual quota reached. Please upgrade your subscription to increase your limits.",
            "RESOURCE_EXHAUSTED: You have exhausted your capacity on this model.",
            "You've hit your usage limit",
            "Billing is not enabled for this project",
            "Rate limit exceeded",
        ]) {
            expect(isSignInError({ code: 403, message }), message).toBe(false);
            expect(isSignInError({ code: 401, message }), message).toBe(false);
        }
    });

    it("takes no other status for a sign-in error", () => {
        expect(isSignInError({ code: 500, message: "Internal error" })).toBe(false);
        expect(isSignInError({ code: 0, message: "Not authenticated" })).toBe(false);
    });
});
