// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { OMARCHY_THEMES } from "@/app/themes/omarchy/omarchy-themes";

/**
 * The themes: the Omarchy palettes (themes/omarchy/_generated.scss), in the order Omarchy lists them, the first being the
 * default. Shown in the AgentMux logo menu's Theme submenu and in Settings > Appearance. Ids must match the schema enum at
 * schema/settings.json `window:theme`. There is no other theme: the Omarchy look is the app's look.
 */
export const THEME_OPTIONS: ReadonlyArray<{ id: string; label: string }> = OMARCHY_THEMES.map(({ id, label }) => ({ id, label }));

/** The theme a window has when it has none of its own and the setting names none (or names one that is gone): the first of the list. */
export const DEFAULT_THEME_ID: string = THEME_OPTIONS[0].id;

/** Whether `themeId` is one of the themes (an id left over from a theme that was dropped is not). */
export function isKnownTheme(themeId: string | undefined | null): themeId is string {
    return typeof themeId === "string" && THEME_OPTIONS.some((t) => t.id === themeId);
}

/**
 * Theme ids that are light-background (the inverse of every other theme's dark-background convention). Consumed by app.tsx
 * to additionally set `data-theme-polarity="light"` on <html> alongside `data-theme="<id>"`: a handful of chrome elements
 * (the Windows caption-button hover tint, the editor and code highlighting) need a light-versus-dark decision without
 * per-theme tuning, and one `[data-theme-polarity="light"]` selector covers every light theme.
 */
export const LIGHT_THEME_IDS: ReadonlySet<string> = new Set(OMARCHY_THEMES.filter((t) => t.light).map((t) => t.id));

/** Whether a theme id is one of the Omarchy palettes, which carry the Omarchy skin (`data-skin="omarchy"`): every theme does. */
export function isOmarchyTheme(themeId: string | undefined | null): boolean {
    return typeof themeId === "string" && themeId.startsWith("omarchy-");
}

/** Whether a theme is a light one. */
export function isLightTheme(themeId: string | undefined | null): boolean {
    return typeof themeId === "string" && LIGHT_THEME_IDS.has(themeId);
}
