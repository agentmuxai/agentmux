// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The theme attributes on the elements a click scopes, and the pending theme they carry until the
 * after-paint hoist (instant theme switch, spec §4.8).
 *
 * Kept apart from `window-appearance` on purpose: the surfaces that mount mid-click (a popover, the
 * modal, the notification stack, the command palette) need only this, and importing the appearance
 * store would pull the window objects and their memos into their module graph.
 */

/** The theme a click wrote for the next frame, with its polarity, until the hoist puts it on `<html>`. */
let pending: { theme: string; light: boolean } | undefined;

/** Remembers what the scoped surfaces must carry until the hoist. */
export function rememberTheme(theme: string, light: boolean): void {
    pending = { theme, light };
}

/** Forgets it once the whole document carries the theme. */
export function clearRememberedTheme(): void {
    pending = undefined;
}

/** The elements the first frame is scoped to: the window header, the displayed tab's container, the
 *  status bar, the window background, and an overlay that is on screen. */
export function themeScopes(): HTMLElement[] {
    if (typeof document === "undefined") return [];
    return Array.from(document.querySelectorAll<HTMLElement>("[data-theme-scope]"));
}

/** Writes (or updates) the theme attributes on one element. No reads, no layout. */
export function applyThemeAttrs(el: Element, theme: string, light: boolean): void {
    if (el.getAttribute("data-theme") !== theme) el.setAttribute("data-theme", theme);
    if (light) {
        if (el.getAttribute("data-theme-polarity") !== "light") el.setAttribute("data-theme-polarity", "light");
    } else if (el.hasAttribute("data-theme-polarity")) {
        el.removeAttribute("data-theme-polarity");
    }
}

export function clearThemeAttrs(el: Element): void {
    el.removeAttribute("data-theme");
    el.removeAttribute("data-theme-polarity");
}

/**
 * A tab's container became, or stopped being, the displayed one; or an overlay mounted (active) or
 * went away. The theme attributes follow: a surface shown between a click and its hoist is themed
 * before it paints, and one that is no longer displayed keeps none of its own.
 */
export function setThemeScopeActive(el: HTMLElement | undefined, active: boolean): void {
    if (!el) return;
    if (!active) {
        el.removeAttribute("data-theme-scope");
        clearThemeAttrs(el);
        return;
    }
    el.setAttribute("data-theme-scope", "");
    if (pending) applyThemeAttrs(el, pending.theme, pending.light);
}
