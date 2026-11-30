// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Whether the person is working in the pin band (the panes pinned to the window) or in the tab that is showing. The
// keyboard focus says so when it is in a pane. It says nothing when it fell to <body>, which a click on a pane's body can
// do (a terminal's canvas, a view with nothing to focus): then the last press says where the person is, so a pane command
// (close, unpin) acts on the pane they clicked and not on the showing tab's selected pane.

type Region = "band" | "tab";

let lastPress: Region | null = null;

function onPress(e: Event): void {
    const target = e.target as Element | null;
    lastPress = target?.closest?.("[data-pin-band]") != null ? "band" : "tab";
}

if (typeof document !== "undefined") {
    // Capture: a pane that stops the press still counts.
    document.addEventListener("pointerdown", onPress, true);
}

/** Whether the person is working in the pin band: the focused element is in it, or nothing holds focus and the last press was. */
export function inPinBand(): boolean {
    if (typeof document === "undefined") return false;
    const focused = document.activeElement;
    if (focused != null && focused !== document.body) return focused.closest("[data-pin-band]") != null;
    return lastPress === "band";
}

/** For tests: forget the last press. */
export function resetPinRegion(): void {
    lastPress = null;
}
