// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A place a link just opened holds its pane's default focus (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md
 * D10, G13). While the place is marked, or until the person presses a key or presses on a control, a pane being focused
 * (the focus manager's `giveBlockFocus`, a view's focus on mount) focuses the place, not the pane's first field: a
 * filter or search box that a pane focuses when it opens does not take the caret from the place, and an agent's open
 * of a row never leaves the person typing into the pane's filter.
 *
 * It decides nothing about whether a pane is focused: an agent's open still takes no focus, and a pane nobody focuses
 * stays as it is. It only answers "what in this pane gets the focus it is given".
 */

/** As long as the mark is shown (place-mark.ts). */
export const LINK_FOCUS_HOLD_MS = 3000;

const holds = new Map<string, { el: HTMLElement; until: number }>();
let listening = false;

/** What the person does next is theirs: any key ends every hold, and so does a press on a control (a field, a button,
 *  a link, anything focusable). A press on a pane's header or empty space only selects the pane, so the place keeps it. */
function endHolds(): void {
    holds.clear();
    document.removeEventListener("pointerdown", onPress, true);
    document.removeEventListener("keydown", endHolds, true);
    listening = false;
}

const CONTROL = 'input, textarea, select, button, a[href], [contenteditable=""], [contenteditable="true"], [tabindex]';

function onPress(e: Event): void {
    const control = e.target instanceof Element ? e.target.closest(CONTROL) : null;
    if (control && ![...holds.values()].some((h) => h.el === control)) endHolds();
}

/** The place `el` holds its pane's default focus for `ms`. */
export function holdPaneFocus(el: HTMLElement, ms = LINK_FOCUS_HOLD_MS): void {
    const blockId = el.closest<HTMLElement>("[data-blockid]")?.dataset.blockid;
    if (!blockId) return;
    holds.set(blockId, { el, until: Date.now() + ms });
    if (listening) return;
    listening = true;
    document.addEventListener("pointerdown", onPress, true);
    document.addEventListener("keydown", endHolds, true);
}

/** The place holding `blockId`'s default focus now, if one is. */
export function heldPaneFocus(blockId: string): HTMLElement | null {
    const hold = holds.get(blockId);
    if (!hold) return null;
    if (Date.now() >= hold.until || !hold.el.isConnected) {
        holds.delete(blockId);
        return null;
    }
    return hold.el;
}

/** Gives `blockId`'s default focus to the place holding it, if one does: true then, and the pane's own first field is
 *  left alone even if the place could not take it. */
export function focusHeldPlace(blockId: string): boolean {
    const el = heldPaneFocus(blockId);
    if (!el) return false;
    if (!el.hasAttribute("tabindex")) el.setAttribute("tabindex", "-1");
    el.focus({ preventScroll: true });
    return true;
}
