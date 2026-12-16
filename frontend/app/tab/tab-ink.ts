// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { TabInk } from "../theme/paint";
import { themeTokens } from "@/app/themes/theme-tokens";
import { settledWindowTheme } from "@/app/store/window-appearance";

/** `#rrggbb` of a theme text token as written (`#f7f7f7`, `rgb(195, 200, 194)`), or undefined for any other form. */
export function parseInkToken(raw: string | undefined | null): string | undefined {
    const value = raw?.trim().toLowerCase();
    if (!value) return undefined;
    if (/^#[0-9a-f]{6}$/.test(value)) return value;
    const m = /^rgb\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})\s*\)$/.exec(value);
    return m ? "#" + [m[1], m[2], m[3]].map((n) => Math.min(255, Number(n)).toString(16).padStart(2, "0")).join("") : undefined;
}

/**
 * The colours the window tabs' labels are drawn in now: the theme's `--main-text-color` (the selected tab) and
 * `--secondary-text-color` (the others). Read from the settled theme's generated token table (an inline value on
 * `root`, when given, wins), never with getComputedStyle (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.4). Undefined
 * when either is not a plain colour; paint.ts then uses the default theme's.
 */
export function currentTabInk(root: Element = document.documentElement): TabInk | undefined {
    const style = (root as HTMLElement).style;
    let selectedRaw = style?.getPropertyValue("--main-text-color").trim();
    let unselectedRaw = style?.getPropertyValue("--secondary-text-color").trim();
    if (!selectedRaw || !unselectedRaw) {
        const tokens = themeTokens(settledWindowTheme());
        selectedRaw ||= tokens["--main-text-color"];
        unselectedRaw ||= tokens["--secondary-text-color"];
    }
    const selected = parseInkToken(selectedRaw);
    const unselected = parseInkToken(unselectedRaw);
    return selected && unselected ? { selected, unselected } : undefined;
}
