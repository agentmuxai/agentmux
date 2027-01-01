// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    PROVIDER_BUSY_TITLE,
    ROUTE_CREDITS_TITLE,
    formatResetTime,
    isProviderBusy,
    isRouteCredits,
    unavailableOfMeta,
} from "./agent-unavailable";

const NOW = new Date(2026, 9, 24, 10, 0).getTime();
const at = (day: number, hour: number, minute = 0) => new Date(2026, 9, day, hour, minute).getTime();
const failure = (f: Record<string, unknown>) => ({ "agent:last_failure": f });

describe("unavailableOfMeta", () => {
    it("is limited on a usage limit whose reset is still ahead, with the reset and its window", () => {
        const meta = failure({ code: "usage_limit", resetsAtMs: at(26, 19), limitWindow: "seven_day" });
        expect(unavailableOfMeta(meta, false, NOW)).toEqual({
            reason: "limited",
            resetsAtMs: at(26, 19),
            limitWindow: "seven_day",
        });
    });

    it("is limited with no time when the provider said none", () => {
        expect(unavailableOfMeta(failure({ code: "usage_limit" }), false, NOW)).toEqual({ reason: "limited" });
    });

    it("is not limited once the reset has passed", () => {
        expect(unavailableOfMeta(failure({ code: "usage_limit", resetsAtMs: NOW - 1 }), false, NOW)).toBeNull();
        expect(unavailableOfMeta(failure({ code: "usage_limit", resetsAtMs: NOW }), false, NOW)).toBeNull();
    });

    it("is signed out on a refused sign-in", () => {
        expect(unavailableOfMeta(failure({ code: "auth" }), false, NOW)).toEqual({ reason: "signed_out" });
        // Srv titles an agent with no sign-in to use: nothing was refused.
        expect(unavailableOfMeta(failure({ code: "auth", title: "Not signed in" }), false, NOW)).toEqual({
            reason: "signed_out",
            notSignedIn: true,
        });
        // Srv titles an unlinked agent whose spawn was refused before it ran: nothing was refused.
        expect(unavailableOfMeta(failure({ code: "auth", title: "No account linked" }), false, NOW)).toEqual({
            reason: "signed_out",
            notSignedIn: true,
        });
        // An actual refused sign-in (401 / bad token) keeps refused words.
        expect(unavailableOfMeta(failure({ code: "auth", title: "Not authenticated" }), false, NOW)).toEqual({
            reason: "signed_out",
        });
    });

    it("is neither while a turn is in flight", () => {
        expect(unavailableOfMeta(failure({ code: "usage_limit", resetsAtMs: at(26, 19) }), true, NOW)).toBeNull();
        expect(unavailableOfMeta(failure({ code: "auth" }), true, NOW)).toBeNull();
    });

    it("ignores transient failures and anything it cannot read", () => {
        for (const code of ["rate_limited", "overloaded", "network", "killed", "unknown_non_zero"]) {
            expect(unavailableOfMeta(failure({ code }), false, NOW)).toBeNull();
        }
        expect(unavailableOfMeta({}, false, NOW)).toBeNull();
        expect(unavailableOfMeta(undefined, false, NOW)).toBeNull();
        expect(unavailableOfMeta({ "agent:last_failure": "usage_limit" }, false, NOW)).toBeNull();
        expect(unavailableOfMeta(failure({ code: "usage_limit", resetsAtMs: "soon" }), false, NOW)).toEqual({
            reason: "limited",
        });
        expect(unavailableOfMeta(failure({ code: "usage_limit", resetsAtMs: -5 }), false, NOW)).toEqual({
            reason: "limited",
        });
    });
});

describe("formatResetTime", () => {
    // The clock text is in the user's locale; compare it to the same call the module makes.
    const hour = (h: number, m = 0) =>
        new Date(2026, 9, 24, h, m).toLocaleTimeString(undefined, {
            hour: "numeric",
            ...(m ? { minute: "2-digit" } : {}),
        });

    it("gives the clock time alone when it is today", () => {
        expect(formatResetTime(at(24, 19), NOW)).toBe(hour(19));
        expect(formatResetTime(at(24, 19, 30), NOW)).toBe(hour(19, 30));
    });

    it("gives the weekday and time within the next six days", () => {
        const text = formatResetTime(at(26, 19), NOW);
        expect(text).toContain(new Date(2026, 9, 26).toLocaleDateString(undefined, { weekday: "short" }));
        expect(text).toContain(hour(19));
    });

    it("gives the date and time after that", () => {
        const text = formatResetTime(at(31, 19), NOW);
        expect(text).toContain(new Date(2026, 9, 31).toLocaleDateString(undefined, { month: "short", day: "numeric" }));
        expect(text).toContain(hour(19));
    });
});

describe("a route out of credits (#47477)", () => {
    const credits = failure({ code: "usage_limit", title: ROUTE_CREDITS_TITLE, resetsAtMs: at(24, 10, 10) });

    it("is limited and marked as the route's balance, not a plan's quota", () => {
        const u = unavailableOfMeta(credits, false, NOW)!;
        expect(u).toEqual({ reason: "limited", routeCredits: true, resetsAtMs: at(24, 10, 10) });
    });

    it("leaves a plan's quota unmarked", () => {
        const u = unavailableOfMeta(failure({ code: "usage_limit", title: "Usage limit reached", resetsAtMs: at(26, 19) }), false, NOW)!;
        expect(u.routeCredits).toBeUndefined();
    });

    it("is read from the stored failure's code and title only", () => {
        expect(isRouteCredits(credits)).toBe(true);
        expect(isRouteCredits(failure({ code: "auth", title: ROUTE_CREDITS_TITLE }))).toBe(false);
        expect(isRouteCredits(failure({ code: "usage_limit" }))).toBe(false);
        expect(isRouteCredits(undefined)).toBe(false);
    });
});

describe("a provider-busy hold (#50472)", () => {
    const busy = (resetsAtMs: number) => failure({ code: "rate_limited", title: PROVIDER_BUSY_TITLE, resetsAtMs });

    it("is limited and marked busy while its reset is still ahead", () => {
        expect(unavailableOfMeta(busy(at(24, 10, 10)), false, NOW)).toEqual({
            reason: "limited",
            providerBusy: true,
            resetsAtMs: at(24, 10, 10),
        });
    });

    it("stops counting once the reset passes", () => {
        expect(unavailableOfMeta(busy(NOW - 1), false, NOW)).toBeNull();
        expect(unavailableOfMeta(busy(NOW), false, NOW)).toBeNull();
    });

    it("needs the busy title and a reset: an ordinary rate limit stays transient", () => {
        expect(unavailableOfMeta(failure({ code: "rate_limited", title: PROVIDER_BUSY_TITLE }), false, NOW)).toBeNull();
        expect(unavailableOfMeta(failure({ code: "rate_limited", title: "Slow down", resetsAtMs: at(24, 11) }), false, NOW)).toBeNull();
        expect(unavailableOfMeta(failure({ code: "rate_limited", resetsAtMs: at(24, 11) }), false, NOW)).toBeNull();
    });

    it("is neither while a turn is in flight", () => {
        expect(unavailableOfMeta(busy(at(24, 10, 10)), true, NOW)).toBeNull();
    });

    it("is read from the stored failure's code and title only", () => {
        expect(isProviderBusy(busy(at(24, 10, 10)))).toBe(true);
        expect(isProviderBusy(failure({ code: "usage_limit", title: PROVIDER_BUSY_TITLE }))).toBe(false);
        expect(isProviderBusy(failure({ code: "rate_limited", title: "Slow down" }))).toBe(false);
        expect(isProviderBusy(undefined)).toBe(false);
    });
});
