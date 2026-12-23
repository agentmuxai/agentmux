// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The window list is in a panel anchored at the bottom, so when a line goes the one above slides under a pointer
 * that has not moved, and a second click there would remove that one, this window's own included. A second press at
 * the same spot is therefore not taken until the lines have settled; a press anywhere else is.
 */

const SETTLE_MS = 700;
/** How far a resting pointer may drift and still be at the same spot. */
const SPOT_PX = 8;

let last: { x: number; y: number; at: number } | null = null;

/** Note a press that will move the lines. A key press (no click count) moves no pointer, and is not noted. */
export function notePress(e: MouseEvent): void {
    if (e.detail > 0) last = { x: e.clientX, y: e.clientY, at: Date.now() };
}

/** The lines moved just now, however long after the press: the settling counts from here. */
export function linesMoved(): void {
    if (last) last.at = Date.now();
}

/** Whether `e` is a second press at the spot of the last one, with the lines not yet settled. */
export function isRepeatedPress(e: MouseEvent): boolean {
    if (e.detail === 0 || !last || Date.now() - last.at >= SETTLE_MS) return false;
    return Math.abs(e.clientX - last.x) <= SPOT_PX && Math.abs(e.clientY - last.y) <= SPOT_PX;
}
