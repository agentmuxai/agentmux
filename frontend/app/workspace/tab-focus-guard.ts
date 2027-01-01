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

const MODIFIER_KEYS = new Set(["Shift", "Control", "Alt", "Meta", "AltGraph", "CapsLock"]);

/** Drops the wait of the tab swapped in before this one. */
let dropCaretWait = (): void => {};

/**
 * A tab just swapped in takes the caret a frame later: `focus()` on a tab just shown reads layout, which would be paid
 * before the frame. The tab left has already lost the caret, so a key typed in between would go nowhere: the first one
 * takes it at once, in its own `keydown`, and what it types lands in the pane.
 */
export function takeCaretAfterPaint(focus: () => void): void {
    dropCaretWait();
    let waiting = true;
    const drop = () => {
        waiting = false;
        window.removeEventListener("keydown", onKey, true);
    };
    function onKey(event: KeyboardEvent): void {
        if (MODIFIER_KEYS.has(event.key)) return;
        if (document.activeElement != null && document.activeElement !== document.body) return;
        drop();
        focus();
    }
    dropCaretWait = drop;
    window.addEventListener("keydown", onKey, true);
    requestAnimationFrame(() =>
        setTimeout(() => {
            // A newer swap took over, or a key took the caret already: asking again finds it there.
            if (dropCaretWait !== drop) return;
            if (waiting) drop();
            focus();
        }, 0)
    );
}
