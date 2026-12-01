// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Which pointer press is going on right now, if any, kept from the window's own pointer events. A context menu runs its
// item on the button's press, so what the item opens (a name box) appears while that press is still going on, and the
// press's own mousedown then reaches the page and moves the focus off it. The name box asks this to tell that blur
// from the person leaving: it holds only against the press it opened in, not a later one.

let down = false;
let presses = 0;
let installed = false;

/** Starts listening (once). Called on load, so a press that opens something is already known when it opens. */
export function trackPointerPress(): void {
    if (installed || typeof window === "undefined") return;
    installed = true;
    window.addEventListener(
        "pointerdown",
        () => {
            down = true;
            presses++;
        },
        true
    );
    for (const type of ["pointerup", "pointercancel", "dragend"]) window.addEventListener(type, () => (down = false), true);
    window.addEventListener("blur", () => (down = false));
}

/** The number of the press now going on (each pointerdown is the next), or null when no button is down. */
export function currentPress(): number | null {
    return down ? presses : null;
}

trackPointerPress();
