// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A link's claim on its pane's default focus (docs/specs/SPEC_DEEP_LINK_FOCUS_2026_11_30.md F1 to F7). A link that
 * names a place in a pane claims the pane's default focus from the moment the resolver has the pane: pending until the
 * view shows the place, then held by the place for as long as its mark (D10). Whatever focuses the pane in that time
 * (the focus manager's `giveBlockFocus`, a view's focus on mount, `focusOnOpen` and so every `autofocus`) focuses the
 * place, or while pending the pane itself, never a field of the pane: a filter or search box a pane focuses when it
 * opens does not take the caret from the place.
 *
 * It decides nothing about whether a pane is focused: an agent's open still takes no focus, and a pane nobody focuses
 * stays as it is. It only answers "what in this pane gets the focus it is given". Any key, or a press on a control,
 * ends every claim: what the person does next is theirs.
 */

/** The pane meta key a link writes its claim under, with the place (the time of the ask). */
export const LINK_CLAIM_META = "deeplink:claim";

/** As long as the mark is shown (place-mark.ts). */
export const LINK_FOCUS_HOLD_MS = 3000;
/** A pending claim no view resolves ends after this (D2). */
export const LINK_FOCUS_PENDING_MS = 2000;

/** `el` null: pending, the place not shown yet. */
const claims = new Map<string, { el: HTMLElement | null; until: number }>();
let listening = false;

/**
 * A claim the link wrote into a new pane's meta with its place (`deeplink:claim`, the time of the ask): the pane is
 * created and may be focused before the resolver learns its id, so the claim is there from the pane's first moment.
 * Read through `readClaimStamps` (the resolver's window code knows the store; this file does not).
 */
let stampOf: (blockId: string) => number | undefined = () => undefined;
/** Stamps no longer pending: their place was shown or released. */
const settled = new Map<string, number>();
/** Every claim asked for before this was ended by the person. */
let endedAt = Number.NEGATIVE_INFINITY;
/** Panes whose hidden input a pending claim gave the pane's focus to, and when. */
const parkedAt = new Map<string, number>();
/** How the window gives a pane its own default focus (the focus manager's; this file does not know it). */
let giveDefaultFocus: (blockId: string) => void = () => {};

/** Any key ends every claim, and so does a press on a control (a field, a button, a link, anything focusable). A press
 *  on a pane's header or empty space only selects the pane, so the claim stays. */
function endClaims(): void {
    claims.clear();
    endedAt = Date.now();
}

const CONTROL = 'input, textarea, select, button, a[href], [contenteditable=""], [contenteditable="true"], [tabindex]';

function onPress(e: Event): void {
    const control = e.target instanceof Element ? e.target.closest(CONTROL) : null;
    if (control && ![...claims.values()].some((c) => c.el === control)) endClaims();
}

function listen(): void {
    if (listening || typeof document === "undefined") return;
    listening = true;
    document.addEventListener("pointerdown", onPress, true);
    document.addEventListener("keydown", endClaims, true);
}

function paneOf(el: Element): string | undefined {
    return el.closest<HTMLElement>("[data-blockid]")?.dataset.blockid;
}

/** F1: how a pane's meta stamp is read. Also starts listening for the person's keys and presses, which end it. */
export function readClaimStamps(read: (blockId: string) => number | undefined): void {
    stampOf = read;
    listen();
}

/** The pending claim `blockId`'s meta stamp makes, if it still is one. */
function stampClaim(blockId: string): { el: null; until: number } | undefined {
    const at = stampOf(blockId);
    if (at === undefined || at <= endedAt || settled.get(blockId) === at) return undefined;
    const until = at + LINK_FOCUS_PENDING_MS;
    return Date.now() < until ? { el: null, until } : undefined;
}

/** The pane's stamp, if any, is settled: the place took over from it, or there is none to wait for. */
function settle(blockId: string): void {
    const at = stampOf(blockId);
    if (at !== undefined) settled.set(blockId, at);
}

/** The live claim on `blockId`, if any. */
function claimOf(blockId: string): { el: HTMLElement | null; until: number } | undefined {
    const claim = claims.get(blockId);
    if (!claim) return stampClaim(blockId);
    if (Date.now() >= claim.until) {
        claims.delete(blockId);
        return undefined;
    }
    // A place a re-render took off the page (a list refreshed under it) is pending again until the view shows it anew:
    // the pane keeps its focus meanwhile, and its filter does not take it in between.
    if (claim.el && !claim.el.isConnected) claim.el = null;
    return claim;
}

/** F1, F2: the link the resolver just opened in `blockId` names a place there; until the view shows it, the pane's
 *  default focus is the pane itself. A place already shown keeps its hold. */
export function claimPaneFocus(blockId: string, ms = LINK_FOCUS_PENDING_MS): void {
    if (claimOf(blockId)?.el) return;
    claims.set(blockId, { el: null, until: Date.now() + ms });
    listen();
}

/** F3: the place `el` is shown, and holds its pane's default focus for `ms`. */
export function holdPaneFocus(el: HTMLElement, ms = LINK_FOCUS_HOLD_MS): void {
    const blockId = paneOf(el);
    if (!blockId) return;
    settle(blockId);
    parkedAt.delete(blockId);
    claims.set(blockId, { el, until: Date.now() + ms });
    listen();
}

/** F3, F5: the view resolved the link without a place to hold (the place is missing, or the place is a form that
 *  focuses its own field): the pane's default focus is as before. */
export function releasePaneFocus(blockId: string): void {
    settle(blockId);
    claims.delete(blockId);
    restoreDefaultFocus(blockId);
}

/** F2, F5: how the window gives a pane its own default focus, once a claim that held it ends without a place. */
export function onClaimEnded(give: (blockId: string) => void): void {
    giveDefaultFocus = give;
}

/**
 * F2, F5: a claim that parked the pane's focus on its hidden input ended without a place (released, or 2 s passed):
 * the pane's default focus is as before, its filter or first field. Not when the person ended it with a key or a press:
 * the focus is where they left it.
 */
function restoreDefaultFocus(blockId: string): void {
    const at = parkedAt.get(blockId);
    if (at === undefined || claimOf(blockId)) return;
    parkedAt.delete(blockId);
    if (at <= endedAt || typeof document === "undefined") return;
    if (document.activeElement?.id === `${blockId}-dummy-focus`) giveDefaultFocus(blockId);
}

/** A link's claim is live on `blockId`, pending or held: a view that shows its place on a selection it also makes on its
 *  own (Memory's agent) shows it as the link's place only then. */
export function paneClaimed(blockId: string): boolean {
    return claimOf(blockId) !== undefined;
}

/** The place holding `blockId`'s default focus now, if one is shown. */
export function heldPaneFocus(blockId: string): HTMLElement | null {
    return claimOf(blockId)?.el ?? null;
}

/** F4: gives `blockId`'s default focus to its claim, if it has one: the place, or while pending the pane's own hidden
 *  input. True then, and the pane's own first field is left alone even if the place could not take it. */
export function focusHeldPlace(blockId: string): boolean {
    const claim = claimOf(blockId);
    if (!claim) return false;
    const el = claim.el ?? (typeof document === "undefined" ? null : document.getElementById(`${blockId}-dummy-focus`));
    if (el && claim.el && !el.hasAttribute("tabindex")) el.setAttribute("tabindex", "-1");
    el?.focus({ preventScroll: true });
    if (!claim.el && el) {
        parkedAt.set(blockId, Date.now());
        setTimeout(() => restoreDefaultFocus(blockId), Math.max(0, claim.until - Date.now()) + 1);
    }
    return true;
}

/** F4: whether a field focusing itself on open (`focusOnOpen`, `autofocus`) must leave the focus alone: its pane has a
 *  live claim and the field is not the claim's place. */
export function focusClaimedAway(el: Element): boolean {
    const blockId = paneOf(el);
    const claim = blockId ? claimOf(blockId) : undefined;
    if (!claim) return false;
    return !(claim.el && (claim.el === el || claim.el.contains(el)));
}
