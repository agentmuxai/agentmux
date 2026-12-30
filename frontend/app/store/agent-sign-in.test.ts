// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { signInStateOf, type SignInFacts } from "./agent-sign-in";

const NOW = 1_000_000;
const authMeta = { "agent:last_failure": { code: "auth", title: "x", retryable: true } };

const facts = (over: Partial<SignInFacts> = {}): SignInFacts => ({
    live: false,
    liveAuthFailure: false,
    meta: undefined,
    launch: "authenticated",
    now: NOW,
    ...over,
});

describe("signInStateOf", () => {
    it("takes the launch flow's answer when nothing says signed out", () => {
        expect(signInStateOf(facts({ launch: "authenticated" }))).toBe("authenticated");
        expect(signInStateOf(facts({ launch: "unknown" }))).toBe("unknown");
        expect(signInStateOf(facts({ launch: "unauthenticated" }))).toBe("unauthenticated");
    });

    it("says signed out for a live auth failure, even mid-turn", () => {
        expect(signInStateOf(facts({ liveAuthFailure: true, live: true }))).toBe("unauthenticated");
    });

    it("says signed out for srv's stored auth failure, so the footer cannot say Logged in under a Signed out pill", () => {
        expect(signInStateOf(facts({ meta: authMeta, launch: "authenticated" }))).toBe("unauthenticated");
    });

    it("says signed out for srv's signed_out runtime state", () => {
        expect(signInStateOf(facts({ runtimeState: "signed_out", launch: "authenticated" }))).toBe("unauthenticated");
    });

    it("lets a turn in flight clear the stored signals", () => {
        expect(signInStateOf(facts({ live: true, meta: authMeta, runtimeState: "signed_out" }))).toBe("authenticated");
    });

    it("never reads another failure class as signed out", () => {
        for (const code of ["usage_limit", "rate_limited", "overloaded", "network", "context_exceeded", "route_refused", "account_refused"]) {
            const meta = { "agent:last_failure": { code, title: "x", retryable: false } };
            expect(signInStateOf(facts({ meta }))).toBe("authenticated");
        }
        expect(signInStateOf(facts({ runtimeState: "limited" }))).toBe("authenticated");
    });
});
