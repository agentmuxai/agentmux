// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How long after a pane's view goes the window has heard from srv whether the pane went too. On its own, so a low-level
 * module that waits this long does not pull in the window's store with pane-in-window.ts.
 */
export const PANE_GONE_AFTER_MS = 5000;

/** How often a window that can't tell is looked at again before the pane is taken to be there. */
const LOOKS = 12;

/** Calls `gone` once `stillThere` says false: looked at after the delay, and again while it can't tell (undefined). */
export function whenPaneGone(stillThere: () => boolean | undefined, gone: () => void, looks = LOOKS): void {
    setTimeout(() => {
        const there = stillThere();
        if (there === false) gone();
        else if (there === undefined && looks > 1) whenPaneGone(stillThere, gone, looks - 1);
    }, PANE_GONE_AFTER_MS);
}

const leftListeners = new Set<(blockId: string) => void>();

/** Hear of a pane this window moved away itself: what was kept for it can go without waiting. */
export function onPaneLeft(listener: (blockId: string) => void): void {
    leftListeners.add(listener);
}

/** The panes `blockIds` have left this window, and their views are gone. */
export function paneLeft(blockIds: readonly string[]): void {
    for (const blockId of blockIds) leftListeners.forEach((listener) => listener(blockId));
}
