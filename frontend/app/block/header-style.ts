// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane header's inline colours: the identity tint (or the fixed default of a non-agent pane) and the text that reads
 * on it, or the backdrop's surface and ink. Header colours are inline styles painted by CSS, so a visible header follows
 * the click's chosen theme in the same frame (its view icon inherits them), while a hidden pane waits for its show
 * (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.5).
 */

import { createMemo, type Accessor, type JSX } from "solid-js";
import { isLightTheme } from "@/app/menu/base-menus";
import { paneTabCapability } from "@/app/store/pane-tab-registry";
import { usePaneSurfaceVisibility } from "@/app/store/surface-theme";
import { currentWindowTheme } from "@/app/store/window-appearance";
import { pickReadableTextColor } from "./autotitle";
import { blockRoleColor } from "./pane-identity";

/** Fixed header background for every non-agent pane with no other color
 * source — see plainHeaderStyle's fallback branch. The single-identity header
 * tint (pane-color-scheme.ts `headerTint`, OKLCH L 0.27) sits at this
 * colour's lightness, so a tinted and a neutral header read as the same
 * surface; low saturation so this one reads as neutral. */
export const NON_AGENT_DEFAULT_HEADER_BG = "hsl(220, 12%, 16%)"; // colour: fixed — the fixed dark fallback header wash for an uncoloured non-agent pane

/**
 * Header background for a non-agent pane (CPU, terminal, browser, editor…)
 * with no color of its own. Dark theme: the fixed NON_AGENT_DEFAULT_HEADER_BG.
 * Light theme: the theme's own block surface, as the uncoloured pills and the
 * mixed-pane tail already use — the dark constant there was a solid slate bar
 * across a light UI (owner report 2026-10-02, the CPU pane).
 */
export function computeNonAgentHeaderBg(isLightTheme: boolean): string {
    return isLightTheme ? "var(--block-bg-solid-color)" : NON_AGENT_DEFAULT_HEADER_BG;
}

/**
 * A header row's own colours, for a pane with no backdrop: the identity tint (or the fixed default of a non-agent pane) and
 * the text that reads on it. `bgOverride` is the tab strip's tail colour (set only by PaneChrome).
 */
function plainHeaderStyle(meta: Block["meta"] | undefined, bgOverride: string | undefined, isLight: boolean): JSX.CSSProperties {
    const style: JSX.CSSProperties = {};
    // One rule for every color source (pane-identity.ts): an explicit
    // "Pane Color" pick (frame:hue) wins over the agent's identity color
    // (SPEC_AGENT_COLOR_2026_08_08.md's `frame:activebordercolor`), which
    // wins over the widget type's color. Whichever it is, the header gets
    // the same subtle OKLCH tint in both themes (pane-color-scheme.ts
    // `headerTint`, since 2026-10-02).
    const isLightTheme = isLight;
    // An explicit override wins over this block's own color: the row is
    // shared with the tab strip's leftover "tail", which must not track
    // whichever tab is active when the pane's tabs disagree on a color
    // (SPEC_PANE_HEADER_TAIL_COLOR_2026_09_21.md). Set only by
    // PaneChrome; every other BlockFrame consumer leaves it undefined
    // and keeps the behavior below unchanged.
    const bg = bgOverride ?? blockRoleColor(meta, isLightTheme, "headerTint");
    if (bg) {
        style["background-color"] = bg;
        style.color = pickReadableTextColor(bg) ?? undefined;
    } else if (paneTabCapability(meta?.view, "header") !== "surface") {
        // Every non-agent pane (terminal, browser, editor, preview,
        // etc.) gets ONE fixed header color instead of the default
        // near-black (--block-bg-solid-color: rgb(0,0,0)) — a single
        // constant, not per-pane-type or randomized. User request
        // 2026-09-20. Dark theme only: see computeNonAgentHeaderBg.
        const fallback = computeNonAgentHeaderBg(isLightTheme);
        style["background-color"] = fallback;
        style.color = pickReadableTextColor(fallback) ?? undefined;
    }
    return style;
}

/** A pane with a backdrop has the backdrop's surface and ink in its header: its identity colour stays on the pill and its bar,
 * not on the row (the tinted row is a pair chosen for the window's own theme, and would not match the pane). */
const BACKDROP_HEADER_STYLE: JSX.CSSProperties = { "background-color": "var(--block-bg-solid-color)", color: "var(--main-text-color)" };

/**
 * A pane header's inline style: the backdrop's surface when the pane has one, else `plainHeaderStyle`. The theme is the
 * click's chosen one while the pane is visible, else its surface theme (a hidden pane waits for its show).
 */
export function usePaneHeaderStyle(
    headerBackdrop: Accessor<unknown>,
    meta: Accessor<Block["meta"] | undefined>,
    bgOverride: Accessor<string | undefined>,
    surfaceTheme: Accessor<string>
): Accessor<JSX.CSSProperties> {
    const visibility = usePaneSurfaceVisibility();
    const theme = createMemo(() => (visibility() === "active" ? currentWindowTheme() : surfaceTheme()));
    return createMemo(() => (headerBackdrop() ? BACKDROP_HEADER_STYLE : plainHeaderStyle(meta(), bgOverride(), isLightTheme(theme()))));
}
