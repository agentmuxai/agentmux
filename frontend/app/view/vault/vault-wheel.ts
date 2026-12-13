// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A popup over the Vault pane does not hold the wheel: the wheel or trackpad over it scrolls the pane's one scroll behind it,
// so a person scrolling through the list is not stopped when the pointer crosses a panel. The popup has no scroll of its own.

/** The pane's scroll container, found from any element inside the pane. */
export const paneScroller = (inside: Element | null | undefined): HTMLElement | null => inside?.closest<HTMLElement>(".vault-scroll") ?? null;

/** Scrolls `scroller` by the wheel's own distance and takes the event, so the popup does not scroll or swallow it. */
export function passWheelToPane(e: WheelEvent, scroller: HTMLElement | null): void {
    if (!scroller) return;
    const unit = e.deltaMode === WheelEvent.DOM_DELTA_LINE ? 16 : e.deltaMode === WheelEvent.DOM_DELTA_PAGE ? scroller.clientHeight : 1;
    scroller.scrollTop += e.deltaY * unit;
    e.preventDefault();
}
