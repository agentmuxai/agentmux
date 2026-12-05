// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { OMARCHY_THEMES } from "@/app/themes/omarchy/omarchy-themes";

/**
 * Theme list shown in the AgentMux logo menu Theme submenu. Order matters
 * for muscle memory — don't reshuffle. Ids must match the schema enum
 * at schema/settings.json `window:theme`, and each theme's SCSS file
 * at frontend/app/themes/<id>.scss.
 */
export const THEME_OPTIONS: ReadonlyArray<{ id: string; label: string }> = [
    { id: "default", label: "Default" },
    { id: "midnight", label: "Midnight" },
    { id: "high-contrast", label: "High Contrast" },
    { id: "monokai", label: "Monokai" },
    { id: "nord", label: "Nord" },
    { id: "dracula", label: "Dracula" },
    { id: "catppuccin", label: "Catppuccin" },
    { id: "tokyo-night", label: "Tokyo Night" },
    { id: "gruvbox", label: "Gruvbox" },
    { id: "light", label: "Light" },
    { id: "catppuccin-latte", label: "Catppuccin Latte" },
    { id: "solarized-light", label: "Solarized Light" },
    { id: "gruvbox-light", label: "Gruvbox Light" },
];

/**
 * Theme ids that are light-background (the inverse of every other theme's
 * dark-background convention). Consumed by app.tsx to additionally set
 * `data-theme-polarity="light"` on <html> alongside `data-theme="<id>"`.
 *
 * Why a separate polarity marker instead of gating CSS on the specific
 * theme id: a handful of chrome elements (e.g. the Windows caption-button
 * hover/press tint, window-controls.win32.scss) need a light-vs-dark
 * decision but don't have (and shouldn't need) per-theme tuning — one
 * `[data-theme-polarity="light"]` selector covers every light theme
 * without hardcoding N theme ids into N call sites, and covers whatever
 * light theme is added next for free.
 * See docs/specs/SPEC_LIGHT_THEME_DEPTH_AND_MORE_THEMES_2026_07_13.md.
 */
export const LIGHT_THEME_IDS: ReadonlySet<string> = new Set([
    "light",
    "catppuccin-latte",
    "solarized-light",
    "gruvbox-light",
]);


/**
 * The Omarchy skin's palettes (themes/omarchy/_generated.scss), listed apart from THEME_OPTIONS: they are a second choice,
 * made in Settings > Appearance > Skin, and the AgentMux themes' own tests walk THEME_OPTIONS.
 */
export const OMARCHY_THEME_OPTIONS: ReadonlyArray<{ id: string; label: string }> = OMARCHY_THEMES.map(({ id, label }) => ({ id, label }));

/** Whether a theme id is one of the Omarchy palettes, which carry the Omarchy skin (`data-skin="omarchy"`). */
export function isOmarchyTheme(themeId: string | undefined | null): boolean {
    return typeof themeId === "string" && themeId.startsWith("omarchy-");
}

/**
 * Whether a theme is a light one: the AgentMux light themes and the light Omarchy palettes. LIGHT_THEME_IDS stays the
 * AgentMux themes alone, because the theme tests walk it against the stylesheets in themes/.
 */
export function isLightTheme(themeId: string | undefined | null): boolean {
    if (typeof themeId !== "string") return false;
    return LIGHT_THEME_IDS.has(themeId) || OMARCHY_THEMES.some((t) => t.id === themeId && t.light);
}
