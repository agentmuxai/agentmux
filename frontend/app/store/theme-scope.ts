// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Theme attribute helpers. The theme is written once on `<html>` in the click's task (instant theme
 * switch, spec §4.2 and §4.8); the `data-theme-scope` marker stays on the elements that mount around
 * a click (header, displayed tab, status bar, overlays) but carries no attributes of its own, so no
 * second style recalc is spent hoisting the theme off them.
 *
 * Kept apart from `window-appearance` on purpose: the surfaces that mount mid-click (a popover, the
 * modal, the notification stack, the command palette) need only this, and importing the appearance
 * store would pull the window objects and their memos into their module graph.
 */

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

/** Marks a surface as one that is on screen (the displayed tab, a mounted overlay) so the layout can find it. */
export function setThemeScopeActive(el: HTMLElement | undefined, active: boolean): void {
    if (!el) return;
    if (active) {
        el.setAttribute("data-theme-scope", "");
    } else {
        el.removeAttribute("data-theme-scope");
        clearThemeAttrs(el);
    }
}
