// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Free and Local tags and the card filters, as data: what each tag says,
 * in which tone, and how fresh the claims behind it are. Pure functions of
 * `provider-access.ts` and a date, so a stale claim is a computed state, not a
 * timer. The card renders these with the kit's `Tag`
 * (docs/specs/SPEC_PROVIDER_CARD_TAGS_FREE_LOCAL_2026_10_29.md §3 and §5).
 */

import { t } from "@/app/i18n/i18n";
import { freeRouteFor } from "./free-routes";
import {
    getProviderAccess,
    type AccessClaim,
    type FreeAccess,
    type LocalAccess,
    type ProviderAccess,
} from "./provider-access";

/** A claim this old gets "checked N days ago, may have changed". */
export const AGING_DAYS = 30;
/** A claim this old turns the Free tag neutral: "Not re-checked since ...". */
export const STALE_DAYS = 90;

export type Freshness = "fresh" | "aging" | "stale";

export interface CheckedNote {
    /** The oldest `verifiedOn` among the claims the tag rests on. */
    date: string;
    state: Freshness;
    /** The muted line at the end of the tooltip. */
    text: string;
}

export interface AccessTag {
    label: "Free" | "Local";
    /** `accent` is blue in the default theme; a stale Free tag is `neutral`. */
    tone: "accent" | "neutral";
    icon: string;
    /** Tooltip lines, at most four, in order. */
    lines: string[];
    checked: CheckedNote;
}

const DAY_MS = 24 * 60 * 60 * 1000;

function dayNumber(iso: string): number {
    const [y, m, d] = iso.split("-").map(Number);
    return Date.UTC(y, m - 1, d) / DAY_MS;
}

/** Whole days from `iso` to `now` (UTC dates); negative for a date in the future. */
export function daysSince(iso: string, now: Date): number {
    return Math.floor(now.getTime() / DAY_MS) - dayNumber(iso);
}

function oldest(claims: AccessClaim[]): string {
    return claims.map((c) => c.verifiedOn).reduce((a, b) => (dayNumber(a) <= dayNumber(b) ? a : b));
}

export function checkedNote(claims: AccessClaim[], now: Date): CheckedNote {
    const date = oldest(claims);
    const days = daysSince(date, now);
    if (days > STALE_DAYS) return { date, state: "stale", text: t("access.checked.stale", { date }) };
    if (days > AGING_DAYS) return { date, state: "aging", text: t("access.checked.aging", { count: days }) };
    return { date, state: "fresh", text: t("access.checked.fresh", { date }) };
}

function freeClaims(free: FreeAccess): AccessClaim[] {
    return [free.limits, ...free.catches];
}

/** The Free tag for a provider: none unless it has a free route that has not expired. */
export function freeTagFor(access: ProviderAccess | undefined, now: Date): AccessTag | null {
    const free = access?.free;
    if (!free) return null;
    if (free.expiresOn && daysSince(free.expiresOn, now) > 0) return null;
    const checked = checkedNote(freeClaims(free), now);
    const lines = [free.lead, free.limits.text, ...free.catches.slice(0, 2).map((c) => c.text)];
    return {
        label: "Free",
        tone: checked.state === "stale" ? "neutral" : "accent",
        icon: "gift",
        lines,
        checked,
    };
}

/** A tooltip's most lines. */
const TAG_LINES = 4;

/**
 * The Free tag a provider shows: its own sign-in's free tier, else the free models its harness reaches through a
 * route. A tier's tooltip also names the route when a line is left.
 */
export function providerFreeTag(provider: string, now: Date): AccessTag | null {
    const own = freeTagFor(getProviderAccess(provider), now);
    const route = freeRouteFor(provider);
    if (!route) return own;
    if (own) {
        if (own.lines.length >= TAG_LINES) return own;
        return { ...own, lines: [...own.lines, t("access.free.alsoRoute")] };
    }
    const checked = checkedNote([route.models, route.privacy], now);
    return {
        label: "Free",
        tone: checked.state === "stale" ? "neutral" : "accent",
        icon: "gift",
        lines: [route.lead, route.models.text, route.how, route.privacy.text],
        checked,
    };
}

/** The Free tag of a pane that is on a free route model now: that model, and the privacy line; null for any other. */
export function onFreeModelTag(provider: string, model: { model: string; label: string; routeLabel: string } | null, now: Date): AccessTag | null {
    const route = freeRouteFor(provider);
    if (!route || !model?.model.endsWith(":free")) return null;
    const lines = [t("access.pane.onFreeLead", { model: model.label.replace(" (free)", ""), route: model.routeLabel }), route.privacy.text];
    return { label: "Free", tone: "accent", icon: "gift", lines, checked: checkedNote([route.privacy], now) };
}

/** The Local tag: the CLI documents a way to use a model on this computer. */
export function localTagFor(access: ProviderAccess | undefined, now: Date): AccessTag | null {
    const local: LocalAccess | undefined = access?.local;
    if (!local) return null;
    const claims = local.note ? [local.how, local.note] : [local.how];
    const lines = [local.how.text];
    if (local.note) lines.push(local.note.text);
    lines.push(
        local.testedOn
            ? t(local.testedOn.ok ? "access.local.worked" : "access.local.failed", { model: local.testedOn.model, date: local.testedOn.date })
            : t("access.local.untested")
    );
    return { label: "Local", tone: "neutral", icon: "house", lines, checked: checkedNote(claims, now) };
}

/** The tags a provider's card shows, in the kit's order: Free, then Local. */
export function accessTagsFor(provider: string, now: Date): AccessTag[] {
    const access = getProviderAccess(provider);
    return [providerFreeTag(provider, now), localTagFor(access, now)].filter((t): t is AccessTag => t !== null);
}

/** The line for the new-agent panel when a provider has a plain answer to give. */
export function plainNoteFor(provider: string, now: Date): { text: string; checked: CheckedNote } | null {
    const plain = getProviderAccess(provider)?.plain;
    return plain ? { text: plain.text, checked: checkedNote([plain], now) } : null;
}

// ── Card filters ────────────────────────────────────────────────────────

export type CardFilter = "free" | "local" | "installed";
export const CARD_FILTERS: readonly CardFilter[] = ["free", "local", "installed"];

export interface FilterableCard {
    provider: string;
    /** From the picker's install probe; `undefined` while it hasn't answered. */
    installed: boolean | undefined;
}

function hasFilter(card: FilterableCard, filter: CardFilter, now: Date): boolean {
    switch (filter) {
        case "free":
            return providerFreeTag(card.provider, now) !== null;
        case "local":
            return localTagFor(getProviderAccess(card.provider), now) !== null;
        case "installed":
            return card.installed === true;
    }
}

/** Selecting more than one narrows: a card has to pass every selected filter. */
export function matchesFilters(card: FilterableCard, selected: ReadonlySet<CardFilter>, now: Date): boolean {
    for (const f of selected) if (!hasFilter(card, f, now)) return false;
    return true;
}

/**
 * Each chip's count: how many cards would be shown with that chip selected on
 * top of what is selected now. A selected chip's count is the current result.
 */
export function filterCounts(
    cards: readonly FilterableCard[],
    selected: ReadonlySet<CardFilter>,
    now: Date
): Record<CardFilter, number> {
    const counts = { free: 0, local: 0, installed: 0 } as Record<CardFilter, number>;
    for (const f of CARD_FILTERS) {
        const withIt = new Set(selected).add(f);
        counts[f] = cards.filter((c) => matchesFilters(c, withIt, now)).length;
    }
    return counts;
}

// ── The free sign-up guide ──────────────────────────────────────────────

export interface FreeGuide {
    lead: string;
    /** See `FreeAccess.titleKey`. Absent keeps the shared "Use {name} for free" heading. */
    titleKey?: "account";
    limits: string;
    /** At most two, as the Free tag's tooltip shows them. */
    catches: string[];
    signupUrl: string;
    steps: string[];
    checked: CheckedNote;
    /** Set while the Free claims are stale: the guide still shows, but says so. */
    stale: boolean;
    /** A card whose free route moved: "For a personal account, use the other provider." */
    successor?: string;
}

/**
 * What the new-agent panel shows a person who is new to a provider that has a
 * free sign-in route: the one link, then what to do after it. `null` for a
 * provider with no free route, an expired one, or one whose route is a pasted
 * key (a key needs somewhere to land that is not built yet), so the panel
 * shows nothing rather than a guide that cannot finish.
 */
export function freeGuideFor(provider: string, now: Date): FreeGuide | null {
    const access = getProviderAccess(provider);
    const tag = freeTagFor(access, now);
    const free = access?.free;
    if (!tag || !free || free.route !== "signin") return null;
    return {
        lead: free.lead,
        titleKey: free.titleKey,
        limits: free.limits.text,
        catches: free.catches.slice(0, 2).map((c) => c.text),
        signupUrl: free.signupUrl,
        steps: free.steps,
        checked: tag.checked,
        stale: tag.checked.state === "stale",
        successor: access?.successor?.text.text,
    };
}
