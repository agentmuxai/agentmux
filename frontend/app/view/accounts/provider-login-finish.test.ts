// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

import type { ProviderLoginOutcome } from "../agent/flows/run-provider-login";
import { applyOutcome } from "./provider-login-finish";

describe("applyOutcome", () => {
    it("says so when the person closed the sign-in terminal, instead of leaving the panel with no result", () => {
        const setError = vi.fn();
        applyOutcome({ setError } as never, "terminal-closed", false);
        expect(setError).toHaveBeenCalledWith(expect.stringMatching(/Sign in pane was closed before a login was detected/));
    });

    it("shows an error for every outcome that did not sign in", () => {
        const failed: ProviderLoginOutcome[] = [
            "inapp-timeout",
            "inapp-ended",
            "inapp-no-keychain",
            "inapp-unfinished",
            "terminal-timeout",
            "terminal-closed",
            "terminal-unavailable",
        ];
        for (const outcome of failed) {
            const setError = vi.fn();
            applyOutcome({ setError } as never, outcome, false);
            expect(setError, outcome).toHaveBeenCalledTimes(1);
        }
    });
});
