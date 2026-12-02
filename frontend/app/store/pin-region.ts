// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which pane the person is working in: the one that holds the keyboard focus, or, when no pane holds it (it fell to
// <body>, as a click on a terminal's canvas can leave it, or it is on a tab pill the person just clicked), the pane they
// last pressed or focused. The showing tab's selected pane does not answer this while a pinned pane is drawn over that
// tab: the pinned pane is a pane of another tab's layout, so a pane command (close, unpin) and the caret after a tab
// switch must go by where the person is, not by the showing tab's selection.

const PANE = "[data-blockid]";

let lastPane: string | null = null;

function paneOf(el: Element | null | undefined): string | null {
    return el?.closest?.(PANE)?.getAttribute("data-blockid") ?? null;
}

function note(e: Event): void {
    const pane = paneOf(e.target as Element | null);
    if (pane) lastPane = pane;
}

if (typeof document !== "undefined") {
    // Capture: a pane that stops the event still counts.
    document.addEventListener("pointerdown", note, true);
    document.addEventListener("focusin", note, true);
}

/** The block id of the pane the person is working in; null before they touched any. */
export function workedPaneBlockId(): string | null {
    if (typeof document === "undefined") return null;
    return paneOf(document.activeElement) ?? lastPane;
}

/** For tests: forget the last pane. */
export function resetPinRegion(): void {
    lastPane = null;
}
