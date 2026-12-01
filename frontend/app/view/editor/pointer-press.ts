// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Whether a pointer button is down right now, kept from the window's own pointer events. A context menu runs its
// item on the button's press, so what the item opens (a name box) appears while that press is still going on, and the
// press's own mousedown then reaches the page and moves the focus off it. The name box asks this to tell that blur
// from the person leaving.

let down = false;
let installed = false;

/** Starts listening (once). Called on load, so a press that opens something is already known when it opens. */
export function trackPointerPress(): void {
    if (installed || typeof window === "undefined") return;
    installed = true;
    window.addEventListener("pointerdown", () => (down = true), true);
    for (const type of ["pointerup", "pointercancel", "dragend"]) window.addEventListener(type, () => (down = false), true);
    window.addEventListener("blur", () => (down = false));
}

export function pointerIsDown(): boolean {
    return down;
}

trackPointerPress();
