// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A popup over the Vault pane does not hold the wheel: the wheel or trackpad over it scrolls the pane's one scroll behind it,
// so a person scrolling through the list is not stopped when the pointer crosses a panel. A popup too tall for the room it has
// (a short or zoomed pane) still scrolls itself first, and passes the wheel on only at its ends.

/** The pane's scroll container, found from any element inside the pane. */
export const paneScroller = (inside: Element | null | undefined): HTMLElement | null => inside?.closest<HTMLElement>(".vault-scroll") ?? null;

/** Whether something between `target` and `panel` can still scroll in the wheel's direction: the panel is taller than its room. */
function panelCanScroll(target: EventTarget | null, panel: HTMLElement | undefined, deltaY: number): boolean {
    for (let node = target instanceof Element ? target : null; node; node = node.parentElement) {
        const overflowY = getComputedStyle(node).overflowY;
        if ((overflowY === "auto" || overflowY === "scroll") && node.scrollHeight > node.clientHeight) {
            const atTop = node.scrollTop <= 0;
            const atBottom = node.scrollTop + node.clientHeight >= node.scrollHeight - 1;
            if ((deltaY < 0 && !atTop) || (deltaY > 0 && !atBottom)) return true;
        }
        if (node === panel) break;
    }
    return false;
}

/**
 * Scrolls `scroller` by the wheel's own distance and takes the event, so the popup does not swallow it. A wheel with Ctrl or Cmd
 * is a zoom, not a scroll: it is left alone. A popup that can still scroll itself in that direction keeps the wheel.
 */
export function passWheelToPane(e: WheelEvent, scroller: HTMLElement | null, panel?: HTMLElement): void {
    if (!scroller || e.ctrlKey || e.metaKey) return;
    if (panelCanScroll(e.target, panel, e.deltaY)) return;
    const unit = e.deltaMode === WheelEvent.DOM_DELTA_LINE ? 16 : e.deltaMode === WheelEvent.DOM_DELTA_PAGE ? scroller.clientHeight : 1;
    scroller.scrollTop += e.deltaY * unit;
    e.preventDefault();
}
