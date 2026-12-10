// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Ask every browser pane the window-tab switch cover is about to reveal for a FRESH frame, and wait until the
 * frames are painted (up to a cap). The cover is one big DOM overlay; a native pane under it is cut away by the
 * host or hidden whole, so the fade uncovers the pane's placeholder, not its page. With the pane's current frame
 * in that placeholder the fade shows the page itself, and the live pane replaces an identical picture when the
 * cover goes — otherwise the page pops in after an empty fade (Linux look check, PR #9763).
 *
 * The frame has to be taken once the destination is displayed, not when the cover goes up: the destination pane
 * may have just been created or made active, and its page has only rendered once the tab has shown. The switch
 * starts this as soon as the tab is on screen, so the capture overlaps the settle wait; the reveal awaits the
 * same promise (`workspace.tsx`).
 *
 * Panes in a hidden window tab are not under the cover on screen and do not answer (use-freeze-frame.ts).
 */
import { WpsDomEvent } from "@/store/mps-events";

/** A slow capture may only delay the fade this long; the cover still lifts for the person who already clicked. */
export const PANE_FREEZE_REFRESH_CAP_MS = 150;

/**
 * Dispatch the refresh and resolve once every answer is in, or the cap runs out. `null` when no browser pane
 * answers — there is no page under the cover, or (for a dispatch at first display) its pane has not mounted yet;
 * `true` when at least one pane painted a fresh frame; `false` when panes answered but none painted before the cap.
 * The reveal asks once more when it did not get `true`, rather than fade over an empty placeholder (task #49764).
 */
export function refreshPaneFreezeFrames(capMs = PANE_FREEZE_REFRESH_CAP_MS): Promise<boolean | null> {
    const waits: Promise<boolean>[] = [];
    window.dispatchEvent(
        new CustomEvent(WpsDomEvent.PaneFreezeRefresh, {
            detail: { wait: (p: Promise<boolean>) => waits.push(p) },
        })
    );
    if (waits.length === 0) return Promise.resolve(null);
    return new Promise<boolean>((resolve) => {
        let settled = false;
        let timer: ReturnType<typeof setTimeout>;
        const finish = (painted: boolean) => {
            if (settled) return;
            settled = true;
            clearTimeout(timer);
            resolve(painted);
        };
        timer = setTimeout(() => finish(false), capMs);
        void Promise.all(waits.map((p) => p.catch(() => false))).then((results) => finish(results.some(Boolean)));
    });
}
