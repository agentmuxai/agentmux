// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A program in a terminal (tmux with `mouse on`, vim, htop) can ask the terminal to report mouse clicks to it. While it does,
// a right-click is the program's: tmux opens its own menu on it. AgentMux's pane menu opening over the same click answered
// the click twice. As in other terminals, Shift sends the click to AgentMux instead, so the pane menu (Copy, Paste, Split,
// ...) is always one Shift away. No import, so it is tested without the app around it.

/** xterm.js's `terminal.modes.mouseTrackingMode`: `none` when no program asked for mouse reports. */
export type MouseTrackingMode = "none" | "x10" | "vt200" | "drag" | "any";

/** Whether this right-click belongs to the program in the terminal and not to the pane menu. */
export function programKeepsRightClick(mode: MouseTrackingMode | string | null | undefined, shiftKey: boolean): boolean {
    return !shiftKey && mode != null && mode !== "none";
}
