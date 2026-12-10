// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Ask every browser pane the window-tab switch cover is about to reveal for a FRESH frame, and wait until the
 * frames are painted (up to a cap). The cover is one big DOM overlay; a native pane under it is cut away by the
 * host or hidden whole, so the fade uncovers the pane's placeholder, not its page. With the pane's current frame
 * in that placeholder the fade shows the page itself, and the live pane replaces an identical picture when the
 * cover goes — otherwise the page pops in after an empty fade (Linux look check, PR #9763).
 *
 * The frame has to be taken at reveal time, not when the cover goes up: the destination pane may have just been
 * created or made active, and its page has only rendered once the tab has settled.
 *
 * Panes in a hidden window tab are not under the cover on screen and do not answer (use-freeze-frame.ts).
 */
export const PANE_FREEZE_REFRESH_EVENT = "pane-freeze-refresh";

/** A slow capture may only delay the fade this long; the cover still lifts for the person who already clicked. */
export const PANE_FREEZE_REFRESH_CAP_MS = 150;

/**
 * Dispatch the refresh and resolve once every frame is painted, or the cap runs out. Resolves at once when no
 * browser pane answers (the common case: a tab with no page under it adds no latency to the switch).
 */
export function refreshPaneFreezeFrames(): Promise<void> {
    const waits: Promise<unknown>[] = [];
    window.dispatchEvent(
        new CustomEvent(PANE_FREEZE_REFRESH_EVENT, {
            detail: { wait: (p: Promise<unknown>) => waits.push(p) },
        })
    );
    if (waits.length === 0) return Promise.resolve();
    return Promise.race([
        Promise.all(waits).then(() => {}),
        new Promise<void>((resolve) => setTimeout(resolve, PANE_FREEZE_REFRESH_CAP_MS)),
    ]).then(() => {});
}
