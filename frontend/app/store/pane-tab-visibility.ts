// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane tab's visibility, the state `usePaneTabVisibility` (`@/app/block/pane-tab-visibility`) reports:
 * `"active"` (on screen), `"dormant"` (a kept-alive tab that is not its pane's front tab, or hidden behind a
 * minimized or maximized pane), or `"windowHidden"` (its window tab is not displayed).
 *
 * Kept in the store layer so theme and element modules can gate on a pane's visibility without importing the block
 * layer that owns the hook (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.5).
 */
export type PaneTabVisibility = "active" | "dormant" | "windowHidden";
