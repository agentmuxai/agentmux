// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { focusOnOpen } from "@/util/focusutil";
import { createSignal } from "solid-js";

/**
 * Where a conversation shows its Up arrow, so Agent History, another tab of the same pane, shows its own in the same
 * place. The conversation stays laid out while History is in front (tab/pane-leaf-members.tsx), so its arrow can be
 * measured at any time. In px of the chrome's zoom, which both are drawn at, from the pane's right and bottom edges.
 */

export interface JumpPlace {
    right: number;
    bottom: number;
}

/** Where it is with nothing else to go by: beside an eye and a Shell button, over an empty message box. */
export const USUAL_JUMP_PLACE: JumpPlace = { right: 75, bottom: 34 };

const arrows = new Map<string, HTMLElement>();
const [stripsArranged, noteArranged] = createSignal(0);

/** Counts the times a conversation's strip put its items somewhere else, also behind another tab: ask again then. */
export { stripsArranged };
export const noteStripArranged = (): void => void noteArranged((n) => n + 1);

/** The tab `blockId`, a conversation or its History, shows its Up arrow in `el`. Returns the way to forget it. */
export function registerJumpArrow(blockId: string, el: HTMLElement): () => void {
    arrows.set(blockId, el);
    return () => {
        if (arrows.get(blockId) === el) arrows.delete(blockId);
    };
}

/** History follows the arrow up to here, about a four-line message. With an open Shell under it, it is far higher. */
export const HIGHEST_JUMP_PLACE = 110;

/** What is under the arrow of the conversation `blockId`: the arrow moves when its height changes. */
export const underJumpArrow = (blockId: string): Element | null | undefined =>
    arrows.get(blockId)?.closest(".agent-view")?.querySelector(".agent-composer-region");

/** Where the conversation `blockId` shows its arrow; undefined while it shows none. */
export function jumpPlaceOf(blockId: string): JumpPlace | undefined {
    const arrow = arrows.get(blockId);
    const pane = arrow?.closest(".agent-view");
    // Its strip, not the arrow, tells the zoom: a small element's width rounded to whole px is off by a percent or two.
    const strip = arrow?.closest<HTMLElement>(".agent-composer-strip");
    if (!arrow || !pane || !strip) return undefined;
    const a = arrow.getBoundingClientRect(); // perf:allow-layout-read — once when History comes to the front or its pane is resized
    const p = pane.getBoundingClientRect(); // perf:allow-layout-read — as above
    const zoom = strip.offsetWidth > 0 ? strip.getBoundingClientRect().width / strip.offsetWidth : 0; // perf:allow-layout-read — as above
    if (zoom === 0) return undefined;
    return { right: (p.right - a.right) / zoom, bottom: Math.min(HIGHEST_JUMP_PLACE, (p.bottom - a.bottom) / zoom) };
}

/**
 * Whether the tab `blockId` has its marked message in view. A long record's rows are measured over several frames after
 * the jump, and the message is somewhere else until then. True as well when it shows no messages: nothing will come.
 */
export function markIsInView(blockId: string): boolean {
    const pane = arrows.get(blockId)?.closest(".agent-view");
    const list = pane?.querySelector(".agent-document");
    if (!list?.querySelector("[data-node-id]")) return true;
    const mark = list.querySelector(".agent-jump-target")?.getBoundingClientRect(); // perf:allow-layout-read — a few frames while History opens
    const view = list.getBoundingClientRect(); // perf:allow-layout-read — as above
    return !!mark && mark.top >= view.top - 1 && mark.top < view.bottom;
}

type Arrow = "up" | "next";
const ARROWS: Record<Arrow, string> = { up: ".agent-jump-last-message", next: ".agent-jump-next-message" };

/** The arrow the keyboard is on, if it is on one. */
export function focusedArrow(): Arrow | undefined {
    const at = document.activeElement;
    return (Object.keys(ARROWS) as Arrow[]).find((arrow) => at?.matches(ARROWS[arrow]));
}

/** The tab `blockId` took the place of the one whose `arrow` had the focus: it goes on here, on Up where there is no Next. */
export function focusArrow(blockId: string, arrow: Arrow | undefined): void {
    const up = arrow && arrows.get(blockId);
    if (!up) return;
    // A frame later: a tab takes no focus until it is drawn in front.
    requestAnimationFrame(() => {
        const next = up.parentElement?.querySelector<HTMLElement>(ARROWS.next);
        focusOnOpen(arrow === "next" && next ? next : up);
    });
}
