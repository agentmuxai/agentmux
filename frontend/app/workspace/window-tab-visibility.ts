// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How window tabs hide and show (`workspace.tsx`), and whether the window tab a
 * component lives in is the displayed one.
 *
 * With `window:keepinactivetabslaidout` (the default,
 * docs/analysis/ANALYSIS_WINDOW_TAB_SWITCH_SMOOTHNESS_2026_09_24.md §6.1–6.2)
 * an inactive tab stays laid out and hides with `opacity: 0` alone, so it has
 * nothing to catch up on when shown — but its streaming agents would keep
 * rendering. Views pause that through the one pane-tab visibility signal
 * (`usePaneTabVisibility`, pane-tab-visibility.ts), which reads
 * `useWindowTabDisplayed` below in both modes.
 */
import { getSettingsKeyAtom } from "@/store/global";
import { createContext, createEffect, useContext, type Accessor } from "solid-js";

/**
 * `window:keepinactivetabslaidout`: on unless set to `false`. The default
 * since the A/B on #3686/#3687 (analysis doc §7); `false` restores the
 * previous `content-visibility: hidden` behavior.
 */
export function keepInactiveTabsLaidOut(): boolean {
    return getSettingsKeyAtom("window:keepinactivetabslaidout")() !== false;
}

/**
 * `window:lighttabshow`: on unless set to `false`. Showing a window tab does less in the click's own task: an agent
 * pane's layout reads wait until the shown frame is drawn (`OneWayFlow.settleOnShow`), and the rows of its
 * live tail skip drawing while off screen (`content-visibility: auto`, set on the root by `workspace.tsx`).
 */
export function lightTabShow(): boolean {
    return getSettingsKeyAtom("window:lighttabshow")() !== false;
}

/**
 * Mark the document while `window:lighttabshow` is on, for the style rules that belong to it
 * (`_document.scss`: the live tail's rows skip drawing off screen). Call once, from the workspace.
 */
export function trackLightTabShow(): void {
    createEffect(() => document.documentElement.toggleAttribute("data-light-tab-show", lightTabShow()));
}

const WindowTabDisplayedContext = createContext<Accessor<boolean>>(() => true);

/** Provided per window tab by `workspace.tsx`: true while that tab is the
 *  displayed one, in BOTH modes (kept laid out, or `content-visibility:
 *  hidden`). Defaults to true outside any window tab (a floating or torn-off
 *  window). Read through `usePaneTabVisibility` (pane-tab-visibility.ts). */
export const WindowTabDisplayedProvider = WindowTabDisplayedContext.Provider;

export function useWindowTabDisplayed(): Accessor<boolean> {
    return useContext(WindowTabDisplayedContext);
}

const WindowTabIdContext = createContext<string | null>(null);

/** Provided per window tab by `workspace.tsx`: the id of the window tab a
 *  component lives in. Null outside any window tab (a floating window). */
export const WindowTabIdProvider = WindowTabIdContext.Provider;

export function useWindowTabId(): string | null {
    return useContext(WindowTabIdContext);
}

/** How a window tab's container hides or shows (`workspace.tsx`). */
export interface TabContainerVisibility {
    "content-visibility": "visible" | "hidden";
    visibility: "hidden" | null;
    /** `"0"` for a tab kept laid out and not shown — see below. */
    opacity: "0" | null;
    "pointer-events": "auto" | "none";
    /** Clips a tab kept laid out and not shown to nothing, so it takes no clicks (a property that is not inherited). */
    "clip-path": "inset(100%)" | null;
    /** `"1"` for the displayed tab, so it is on top of a tab still leaving. */
    "z-index": "1" | null;
    /** The tab is kept laid out and not shown; its agents pause rendering. */
    hiddenLaidOut: boolean;
    /**
     * Set on a tab kept laid out and not shown, to take it out of the accessibility tree. An attribute with no style
     * effect: `visibility`, `pointer-events` and `inert` all restyle every element below the container when flipped
     * (about 57,000 for 20 agent panes, 570 to 880 ms in the click that showed it). Focus is kept out of it by
     * `tab-focus-guard.ts`.
     */
    ariaHidden: boolean;
}

/**
 * - Default: an inactive tab is `content-visibility: hidden`, which skips its
 *   layout until it's shown again.
 * - `keepLaidOut`: every tab stays `content-visibility: visible` (laid out),
 *   and an inactive one is `opacity: 0`, with no inherited property changed: it is not
 *   painted, and showing it again restyles nothing below the container.
 * - Either way, only the displayed tab takes pointer events, and the reveal
 *   gate (`gated`) hides the displayed tab while it settles.
 */
export function tabContainerVisibility(
    displayed: boolean,
    keepLaidOut: boolean,
    gated: boolean,
    /**
     * The tab was displayed until this frame (kept laid out only). For a
     * couple of frames it hides with `content-visibility: hidden`, under the
     * displayed tab, which also skips the tab's paint (`opacity: 0` alone did
     * not), and only then goes back to `content-visibility: visible`
     * (docs/analysis/ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30.md §7).
     */
    leaving = false,
    /**
     * Skip this tab's layout for now, though it is kept laid out: the window is
     * being resized, or the resize just ended and the tab hasn't caught up yet
     * (workspace.tsx). Laying every hidden tab out on every frame of a resize
     * starved the renderer
     * (docs/analysis/ANALYSIS_WINDOW_RESIZE_REPAINT_LAG_2026_10_06.md). Only
     * a hidden tab is affected; the displayed one always lays out.
     */
    deferLayout = false
): TabContainerVisibility {
    const hiddenLaidOut = keepLaidOut && !displayed;
    if (hiddenLaidOut && leaving) {
        return {
            "content-visibility": "hidden",
            visibility: null,
            opacity: "0",
            "pointer-events": "auto",
            "clip-path": "inset(100%)",
            "z-index": null,
            hiddenLaidOut,
            ariaHidden: true,
        };
    }
    return {
        "content-visibility": displayed || (keepLaidOut && !deferLayout) ? "visible" : "hidden",
        // Only the reveal gate sets it, on the tab being revealed. A tab kept laid out is hidden by the opacity and the
        // `opacity` alone, never by an inherited property: flipping `visibility` or `pointer-events` on the container
        // restyled the whole tab each time it was shown or hidden.
        visibility: gated ? "hidden" : null,
        // Nothing paints through opacity 0 (a `visibility` transition, or an explicit `visibility: visible`, showed up as a
        // brief "ghost" over the newly shown tab). SPEC_PANE_TAB_CONTRACT_V1_2026_09_24.md §1.
        opacity: hiddenLaidOut ? "0" : null,
        // A tab kept laid out stays `auto`: the displayed tab (z-index) is above it and takes the clicks.
        "pointer-events": displayed || hiddenLaidOut ? "auto" : "none",
        // Not `pointer-events: none` (inherited): with the reveal gate up the displayed tab does not hit-test, and a click
        // would reach the controls of the tab under it.
        "clip-path": hiddenLaidOut ? "inset(100%)" : null,
        "z-index": displayed ? "1" : null,
        hiddenLaidOut,
        ariaHidden: hiddenLaidOut,
    };
}

/**
 * Which window tab to display: the committed `activetabid`, or the tab a
 * `setActiveTab` is switching to when it exists and inactive tabs are kept
 * laid out — so a switch swaps in the same frame as the optimistic pill
 * instead of after the round trip
 * (docs/analysis/ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30.md §5.2),
 * warm or cold alike: a tab never shown yet draws its pane shells and loading
 * covers, and its bodies follow in turns (block/mount-turns.ts), so there is
 * nothing half-built for a reveal gate to hide
 * (docs/specs/SPEC_INSTANT_TAB_SWITCH_FEEDBACK_2026_12_03.md §4.1).
 */
export function resolveDisplayedTabId(input: {
    committed: string;
    intent: string | null;
    tabIds: readonly string[];
    keepLaidOut: boolean;
}): string {
    const { committed, intent, tabIds, keepLaidOut } = input;
    if (intent == null || intent === committed) return committed;
    return keepLaidOut && tabIds.includes(intent) ? intent : committed;
}
