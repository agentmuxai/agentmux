// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Keeps keyboard focus out of a window tab that is kept laid out and not shown (`window-tab-visibility.ts`).
 *
 * Such a tab hides with `opacity: 0` and no inherited property, which costs nothing to flip but leaves its controls
 * focusable. `inert` would make them unreachable, but it restyles the whole subtree on each flip (about 750 ms for 20
 * agent panes), as `visibility` and `pointer-events` did. So focus that lands in a hidden tab is moved out again.
 */

const TABBABLE =
    'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"]), [contenteditable="true"]';

/** Tabbable elements on screen (not in a hidden window tab, nor in a dormant pane tab), in document order. */
function tabbableOutsideHiddenTabs(): HTMLElement[] {
    return [...document.querySelectorAll<HTMLElement>(TABBABLE)].filter(
        (el) =>
            el.closest("[data-window-tab-hidden]") == null &&
            el.getAttribute("tabindex") !== "-1" &&
            (typeof el.checkVisibility !== "function" || el.checkVisibility({ visibilityProperty: true, checkVisibilityCSS: true } as CheckVisibilityOptions))
    );
}

/** A window tab was just hidden: take focus out of it, as its `visibility: hidden` used to. */
export function blurFocusInHiddenTab(): void {
    const active = document.activeElement as HTMLElement | null;
    if (active && active !== document.body && active.closest("[data-window-tab-hidden]") != null) active.blur();
}

/**
 * Focus moved into a hidden tab. Coming from a control that is on screen (the Tab key walking past the end of the shown
 * tab, or Shift+Tab back past its start) it goes on to the next one in that direction, wrapping at the ends; focus
 * placed there by a script, or with no origin, is just taken away.
 */
export function keepFocusOutOfHiddenTab(event: FocusEvent): void {
    const target = event.target as HTMLElement | null;
    if (!target || target.closest("[data-window-tab-hidden]") == null) return;
    const from = event.relatedTarget as HTMLElement | null;
    target.blur();
    if (!from || !from.isConnected || from.closest("[data-window-tab-hidden]") != null) return;
    const shown = tabbableOutsideHiddenTabs();
    if (shown.length === 0) return;
    const forward = (from.compareDocumentPosition(target) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
    const next = forward
        ? (shown.find((el) => (from.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0 && el !== from) ?? shown[0])
        : ([...shown].reverse().find((el) => (from.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_PRECEDING) !== 0) ??
          shown[shown.length - 1]);
    next.focus();
}
