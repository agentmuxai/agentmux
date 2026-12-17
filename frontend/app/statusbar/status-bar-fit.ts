// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { fitToWidth } from "@/app/element/width-fit";

/** A slot's fit tier: 0 is the first it is shed at, before anything else of the bar is shed (an item that comes and goes). */
export type DropAt = 0 | 1 | 2 | 3 | 4;

/** The summary's id in the status bar registry. */
export const SUMMARY_ID = "agentmux:summary";
/** The Graphics item's id: the one place the status bar says that this window's page is busy. */
export const GPU_ID = "agentmux:gpu";
/** The dreams item's id: kept while a retirement counts down, because the countdown has a veto and no other row says it runs. */
export const DREAMS_ID = "agentmux:dreams";
/** The notifications item's id: kept while anything is unread, because its badge is the only place that says so. */
export const NOTIFICATIONS_ID = "agentmux:notifications";
/** The token count's id: the item that carries the dot for AgentMux's own failing model calls. */
export const TOKEN_USAGE_ID = "agentmux:token-usage";

/**
 * The fit tier at which a status bar slot goes in a narrow bar. The summary is where a request that waits on the
 * person is kept once its toast has gone, so while anything waits it is never dropped (every other item that can go
 * has gone before the last tier); the others keep their own. The token count is kept in the same way while AgentMux's
 * own model calls are failing, because its red dot is the only place that says so: from the tier it would go at, it
 * shrinks to the dot (StatusBar.scss). The notifications item is kept while anything is unread. The Graphics item is kept in the same way while this window's page is busy,
 * because its red colour is the only place that says so. The dreams item is kept while a retirement counts down (it
 * shrinks to its icon and total, StatusBar.scss).
 */
export function slotDropAt(
    id: string,
    base: DropAt | undefined,
    waiting: boolean,
    failing = false,
    busy = false,
    counting = false,
    unread = false
): DropAt | undefined {
    if (id === SUMMARY_ID && waiting) return undefined;
    if (id === TOKEN_USAGE_ID && failing) return undefined;
    if (id === GPU_ID && busy) return undefined;
    if (id === DREAMS_ID && counting) return undefined;
    if (id === NOTIFICATIONS_ID && unread) return undefined;
    return base;
}

/**
 * What a bar short of room does, in this order, each step on top of the ones before it, and only as far as it must
 * (the operator's rule: the fewest rows, so give up the least first). The order is written here once; StatusBar.scss
 * says what each step does, by its `data-fit` value; a bar that fits as it is has no `data-fit`.
 *
 *  1. `short`: long labels give way to short forms (memory in whole units, no R and W, no GFX label); nothing is hidden.
 *  2. `low`: the slots that drop at 0, the ones that come and go on their own, are hidden.
 *  3. `rows`: the bar goes onto rows, the left items and the right group in one flow, so it takes the fewest rows they
 *     need (the right group shares the last row of the left items when it fits there), up to MAX_ROWS rows.
 *  4. `1`..`4`: only a bar still too tall then hides the slots that drop at that tier or lower, as before.
 *
 * The bar is latched (width-fit.ts): once it has gone to a step because of how long its values are, it stays until its
 * width changes.
 */
export const FIT_ORDER = ["short", "low", "rows", "1", "2", "3", "4"] as const;

/** The `data-fit` values, as width-fit.ts steps through them. */
export const FIT_TIERS: readonly string[] = FIT_ORDER;

/** The steps from which the bar is on rows. */
export const ROW_TIERS: readonly string[] = FIT_ORDER.slice(FIT_ORDER.indexOf("rows"));

/** The most rows the bar takes before it sheds items (the cap is on the bar's height in StatusBar.scss). */
export const MAX_ROWS = 3;

/** How much taller than its cap the bar's content is, in px, or 0: more than MAX_ROWS rows is too narrow a bar. */
export function barOverrun(bar: HTMLElement): number {
    const over = bar.scrollHeight - bar.clientHeight;
    return over > 1 ? over : 0;
}

/**
 * Fits the bar again, from one row, once its items have been laid out. The fit runs when the bar's own parts change
 * size, and an item that shows or goes away while its slot is hidden changes none; and a latched bar never goes back
 * on its own when a value changes. A transient item that pushed the bar to a second row or a higher tier would
 * otherwise leave it there until the window is resized: an item that shows or goes is a change of what the bar
 * holds, not a value changing length, so it asks for a fresh fit.
 */
export function refitStatusBar(): void {
    const bar = document.querySelector<HTMLElement>(".status-bar");
    if (bar) requestAnimationFrame(() => fitToWidth(bar, FIT_TIERS, barOverrun, true));
}
