// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The mark on a place a link opened (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md D10, G13): a static
 * outline held for three seconds, so the person sees the place with every animation off; it has no motion for the
 * motion policy to remove. A person's own open also moves focus to the place; an agent's never does. The place holds its
 * pane's default focus while marked (link-focus.ts), so a pane focusing its filter late does not take the caret from it.
 */

import { holdPaneFocus } from "@/util/link-focus";
import "./place-mark.scss";

const PLACE_MARK_MS = 3000;
const PLACE_MARK_CLASS = "deeplink-place-mark";

const timers = new WeakMap<HTMLElement, ReturnType<typeof setTimeout>>();

/** Scroll `el` into view and outline it for PLACE_MARK_MS; with `focus`, move focus to it without scrolling again. */
export function markPlace(el: HTMLElement, opts: { focus?: boolean } = {}): void {
    el.scrollIntoView?.({ block: "center" });
    clearTimeout(timers.get(el));
    el.classList.add(PLACE_MARK_CLASS);
    timers.set(
        el,
        setTimeout(() => el.classList.remove(PLACE_MARK_CLASS), PLACE_MARK_MS)
    );
    holdPlace(el, opts);
}

/**
 * `el` holds its pane's default focus for as long as a mark (link-focus.ts F3): whoever focuses the pane meanwhile
 * focuses `el`, not the pane's filter. With `focus` (a person's own open), focus moves to it now. For a place shown
 * by another element than the one marked (a Kanban task: its card is marked, its drawer's heading holds the focus).
 */
export function holdPlace(el: HTMLElement, opts: { focus?: boolean } = {}): void {
    holdPaneFocus(el, PLACE_MARK_MS);
    if (!el.hasAttribute("tabindex")) el.setAttribute("tabindex", "-1");
    if (opts.focus) el.focus({ preventScroll: true });
}
