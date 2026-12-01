// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What a window holds while a dragged floater is over it (redock-ghost.ts): the target the host keeps for it, the
// floater it has asked the host to make see-through, and the header it flashes. Each is a small state with one way in
// and one way out, kept apart so the listener reads as the rule it follows.

import { beginHover, type Hover } from "@/app/element/drop-blink-clock";
import { getApi } from "@/store/global";
import { fireAndForget } from "@/util/util";

/** The target the host holds for this window: only while a guide (or a header) is under the pointer. */
export function createHeldTarget(myLabel: string): (blockId: string | null, dir: number | null) => void {
    let key: string | null = null;
    return (blockId, dir) => {
        const next = blockId == null ? null : `${blockId}:${dir}`;
        // This runs on every preview sample: an IPC per heartbeat for a target already held, or to clear one
        // that was never set, would be pure waste.
        if (next === key) return;
        key = next;
        // Clear the stored ghost state for this window so a stale direction cannot bleed into the next drop.
        fireAndForget(async () => {
            await getApi().windows.setFloatingRedockTarget(myLabel, blockId, dir);
        });
    };
}

/**
 * The floater this window has asked the host to make see-through, while it has. The host owns the opacity (it knows
 * what the floater had and gives it back); a window that is no longer the one showing the drop asks for the floater
 * back, which the host ignores when another window has taken the drop since.
 */
export function createFloaterFade(myLabel: string): (floater: string | null) => void {
    let faded: string | null = null;
    return (floater) => {
        if (floater === faded) return;
        const prev = faded;
        faded = floater;
        const ask = (label: string, wanted: boolean) =>
            fireAndForget(async () => {
                await getApi().windows.setFloaterFade(label, myLabel, wanted);
            });
        if (prev) ask(prev, false);
        if (floater) ask(floater, true);
    };
}

const FLASH_CLASSES = ["pane-header--foreign-hover", "pane-header--no-blink", "pane-header--no-invert"];

/** The header the floater would join, flashing as a tab dragged onto it flashes, within the window's flash budget. */
export function createHeaderFlash(): { on: (header: HTMLElement, area: number) => void; off: () => void } {
    let header: HTMLElement | null = null;
    let hover: Hover | null = null;
    const off = () => {
        header?.classList.remove(...FLASH_CLASSES);
        hover?.end();
        hover = null;
        header = null;
    };
    const on = (next: HTMLElement, area: number) => {
        if (next === header) return;
        off();
        hover = beginHover(performance.now(), area);
        next.classList.add("pane-header--foreign-hover");
        next.classList.toggle("pane-header--no-blink", hover.kind === "steady");
        next.classList.toggle("pane-header--no-invert", hover.kind === "plain");
        header = next;
    };
    return { on, off };
}
