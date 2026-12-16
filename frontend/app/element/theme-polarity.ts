// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether the window's theme is a light one, from the settled window theme. For a library that paints its own colours at
 * render time (a diagram) and so has to be told the polarity and re-run when the theme flips; code that only colours
 * text uses the CSS rule on the same marker (shiki-themed.scss) and needs nothing from here.
 *
 * It reads `settledWindowTheme()`, not the `data-theme-polarity` attribute: the attribute flips in the click that asked
 * for the theme, while this flips after the frame that painted it, so a diagram re-renders after the response, never in
 * the click (docs/specs/SPEC_INSTANT_THEME_SWITCH_2026_12_10.md §4.4).
 */

import { createMemo, createRoot, type Accessor } from "solid-js";

import type { PaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { isLightTheme } from "@/app/menu/base-menus";
import { themeForSurface } from "@/app/store/surface-theme";
import { settledWindowTheme } from "@/app/store/window-appearance";

export type ThemePolarity = "light" | "dark";

const polarity = createRoot(() =>
    createMemo<ThemePolarity>(() => (isLightTheme(settledWindowTheme()) ? "light" : "dark"))
);

/** The current polarity. Reactive; it flips once the theme has settled after its paint. */
export function themePolarity(): Accessor<ThemePolarity> {
    return polarity;
}

/**
 * The polarity for one surface, gated on its visibility: a hidden diagram does not subscribe to the settled
 * theme and flips when shown (`usePaneTabVisibility`), before its first paint (SPEC_INSTANT_THEME_SWITCH §4.5).
 */
export function themePolarityForSurface(visibility: Accessor<PaneTabVisibility>): Accessor<ThemePolarity> {
    const theme = themeForSurface(visibility);
    return createMemo<ThemePolarity>(() => (isLightTheme(theme()) ? "light" : "dark"));
}
