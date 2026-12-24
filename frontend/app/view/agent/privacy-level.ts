// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's privacy level as its card shows it (`docs/specs/SPEC_PRIVACY_LEVEL_PER_PROVIDER_2026_12_15.md` sections 3
 * and 4): the lower of its provider's and its route's. `crates/srv-core/src/privacy.rs` is what answers a level for
 * everything that acts on it; this mirrors it for the chip, and `privacy-cases.json` (read by that module's tests and
 * by this one's) pins the two to the same answers.
 */

export type PrivacyLevel = "private" | "trusted" | "limited";

/** In the order a row offers them: the strictest first, so the lower of two is the one that comes first. */
export const PRIVACY_LEVELS: readonly PrivacyLevel[] = ["limited", "trusted", "private"];

/** The level each model route has until the person sets one. A route not named here is limited. */
export const ROUTE_DEFAULTS: Readonly<Record<string, PrivacyLevel>> = {
    openrouter: "limited",
    anthropic: "trusted",
    bedrock: "private",
    own: "private",
};

/** The level each harness or CLI sign-in has until the person sets one. One not named here is limited. */
export const PROVIDER_DEFAULTS: Readonly<Record<string, PrivacyLevel>> = {
    claude: "trusted",
    codex: "trusted",
    gemini: "limited",
    agy: "limited",
    grok: "limited",
    muse: "limited",
    dsh: "limited",
    copilot: "limited",
    pi: "limited",
    opencode: "limited",
    hermes: "limited",
};

/** Harnesses with no vendor of their own: on a model route they take the route's level, unless the person set one. */
const ROUTE_AGNOSTIC: readonly string[] = ["pi", "opencode", "hermes"];

/** Whether `provider` is a harness that takes its route's level while the person has set none. */
export const isRouteAgnostic = (provider: string): boolean => ROUTE_AGNOSTIC.includes(provider);

/** The level a row shows: the stored one when it is one of the three names, else the default. */
export function privacyShown(stored: unknown, fallback: PrivacyLevel): PrivacyLevel {
    const name = typeof stored === "string" ? stored.trim().toLowerCase() : "";
    return PRIVACY_LEVELS.find((l) => l === name) ?? fallback;
}

const lower = (a: PrivacyLevel, b: PrivacyLevel): PrivacyLevel => (PRIVACY_LEVELS.indexOf(a) <= PRIVACY_LEVELS.indexOf(b) ? a : b);

export const routeLevel = (settings: Record<string, unknown>, route: string): PrivacyLevel =>
    privacyShown(settings[`model:privacy:${route}`], ROUTE_DEFAULTS[route] ?? "limited");

const providerLevel = (settings: Record<string, unknown>, provider: string): PrivacyLevel =>
    privacyShown(settings[`provider:privacy:${provider}`], PROVIDER_DEFAULTS[provider] ?? "limited");

/** The level of an agent: its provider's and its route's, whichever is lower. `route` is empty off a model route. */
export function agentPrivacy(settings: Record<string, unknown>, provider: string, route: string | null | undefined): PrivacyLevel {
    const own = providerLevel(settings, provider);
    if (!route) return own;
    const onRoute = routeLevel(settings, route);
    if (!ROUTE_AGNOSTIC.includes(provider)) return lower(own, onRoute);
    const set = privacyShown(settings[`provider:privacy:${provider}`], "private");
    return lower(set, onRoute);
}
