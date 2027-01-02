// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether an agent can't start a turn: out of quota until a reset, or signed out. srv derives these as
 * the `limited` and `signed_out` states (`agent_state.rs`); a pane's own renderer gets the same answer
 * from the failure srv stored on its block (`agent:last_failure`), by the same rule, so a Swarm row
 * needs no call for it. The words for it are the unavailable panel's projection
 * (`view/agent/unavailable/unavailable-projection.ts`), so every surface says the same thing.
 * docs/specs/SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §3.2, §4.4.
 */

import type { UnavailableReason } from "./agent-status";

/** The block meta key srv stores the last classified failure under. */
const META_LAST_FAILURE = "agent:last_failure";

/** The title srv gives a usage limit whose cause is a model route with no credits left (`agents/failure.rs`). */
export const ROUTE_CREDITS_TITLE = "The model route is out of credits";

/** Whether the pane's stored failure is the route-out-of-credits one, not a plan's quota. */
export function isRouteCredits(meta: Record<string, unknown> | null | undefined): boolean {
    const failure = meta?.[META_LAST_FAILURE] as { code?: unknown; title?: unknown } | null | undefined;
    return failure?.code === "usage_limit" && failure.title === ROUTE_CREDITS_TITLE;
}

/** What srv's spawn gate says of a saved model route it can't use (`MODEL_ROUTE_UNUSABLE_MARK` in `resolver/errors.rs`). */
const UNUSABLE_ROUTE_MARK = "model route can't be used";

/** Whether a stored failure is that one. AgentMux refused the start itself and asked no route, so no key is at fault. */
export function isUnusableRoute(failure: unknown): boolean {
    const f = failure as { code?: unknown; detail?: unknown } | null | undefined;
    return f?.code === "route_refused" && typeof f.detail === "string" && f.detail.includes(UNUSABLE_ROUTE_MARK);
}

/** The title srv gives a rate limit it stored itself once the provider stayed busy through every retry (`agents/failure.rs`). */
export const PROVIDER_BUSY_TITLE = "The provider is busy";

/** Whether the pane's stored failure is srv's provider-busy hold, not an ordinary transient rate limit. */
export function isProviderBusy(meta: Record<string, unknown> | null | undefined): boolean {
    const failure = meta?.[META_LAST_FAILURE] as { code?: unknown; title?: unknown } | null | undefined;
    return failure?.code === "rate_limited" && failure.title === PROVIDER_BUSY_TITLE;
}

export interface AgentUnavailable {
    reason: UnavailableReason;
    /** Signed out because this API key was rejected: who issued it, as a person says it. */
    key?: string;
    /** There is no sign-in to use (none yet, or one that has gone blank): no request was refused. */
    notSignedIn?: true;
    /** The route's balance stopped it, not a plan's quota: its time is only when a message may try again. */
    routeCredits?: true;
    /** The provider stayed busy through every retry, so srv holds messages to it until the reset. */
    providerBusy?: true;
    /** When the limit lifts (Unix ms), if the provider said. */
    resetsAtMs?: number;
    /** The provider's name for the limit's window, such as `five_hour` or `seven_day`. */
    limitWindow?: string;
}

/** Srv's title for a sign-in failure where there is no sign-in to use (`failure_rules.rs`): no request was refused. */
export const NOT_SIGNED_IN_TITLE = "Not signed in";

/** Srv's title for an agent with no account linked at spawn time (`failure.rs` `NO_ACCOUNT_LINKED_TITLE`). */
export const NO_ACCOUNT_LINKED_TITLE = "No account linked";

/**
 * Whether the provider refused this API key: its account is marked so, or a turn was refused on it. The one rule for every
 * surface that says "rejected". A signed-out agent for another reason (no sign-in found, a key that could not be read) is
 * not one: the person would replace a good key.
 */
export function keyWasRefused(
    accountStatus: string | undefined,
    failure: { code?: unknown; title?: unknown; turnAttempted?: boolean } | null | undefined
): boolean {
    if (accountStatus === "invalid" || accountStatus === "expired") return true;
    if (failure?.code !== "auth" || failure.turnAttempted === false) return false;
    return failure.title !== NOT_SIGNED_IN_TITLE && failure.title !== NO_ACCOUNT_LINKED_TITLE;
}

/**
 * Why the agent can't start a turn, or `null` when it can. A turn in flight wins: it is
 * evidence the agent can work. A usage limit counts until its reset passes (with no
 * reset known, until something clears the failure); a refused sign-in counts until
 * something clears it. Srv's provider-busy hold (a stored `rate_limited` failure with
 * that title and a reset still ahead) counts until its reset, like a usage limit.
 * Other failures are transient and don't count.
 */
export function unavailableOfMeta(
    meta: Record<string, unknown> | null | undefined,
    live: boolean,
    now: number
): AgentUnavailable | null {
    if (live) return null;
    const failure = meta?.[META_LAST_FAILURE];
    if (!failure || typeof failure !== "object") return null;
    const { code, resetsAtMs, limitWindow } = failure as {
        code?: unknown;
        resetsAtMs?: unknown;
        limitWindow?: unknown;
    };
    if (code === "auth") {
        const title = (failure as { title?: unknown }).title;
        const none = title === NOT_SIGNED_IN_TITLE || title === NO_ACCOUNT_LINKED_TITLE;
        return { reason: "signed_out", ...(none ? { notSignedIn: true as const } : {}) };
    }
    const providerBusy = isProviderBusy(meta);
    if (code !== "usage_limit" && !providerBusy) return null;
    const resets =
        typeof resetsAtMs === "number" && Number.isFinite(resetsAtMs) && resetsAtMs > 0 ? resetsAtMs : undefined;
    if (resets !== undefined && resets <= now) return null;
    // Srv stores a reset on its busy hold; a rate limit carrying that title and no
    // reset ahead is an ordinary transient rate limit, not the hold.
    if (providerBusy && resets === undefined) return null;
    return {
        reason: "limited",
        ...(providerBusy ? { providerBusy: true as const } : {}),
        ...(isRouteCredits(meta) ? { routeCredits: true as const } : {}),
        ...(resets !== undefined ? { resetsAtMs: resets } : {}),
        ...(typeof limitWindow === "string" && limitWindow ? { limitWindow } : {}),
    };
}

const DAY_MS = 24 * 60 * 60 * 1000;

/** `7 PM`, or `7:30 PM` when it is not on the hour. */
function clock(date: Date): string {
    return date.toLocaleTimeString(undefined, {
        hour: "numeric",
        ...(date.getMinutes() ? { minute: "2-digit" } : {}),
    });
}

/**
 * When a limit lifts, in the user's own clock: `7 PM` if it is today, `Sun 7 PM` within the
 * next six days, and `Oct 26, 7 PM` after that.
 */
export function formatResetTime(resetsAtMs: number, now: number): string {
    const reset = new Date(resetsAtMs);
    if (reset.toDateString() === new Date(now).toDateString()) return clock(reset);
    if (resetsAtMs - now < 6 * DAY_MS) {
        return `${reset.toLocaleDateString(undefined, { weekday: "short" })} ${clock(reset)}`;
    }
    return `${reset.toLocaleDateString(undefined, { month: "short", day: "numeric" })}, ${clock(reset)}`;
}
