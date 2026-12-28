// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The person's place on the board across the switch between columns side by side (each scrolls) and stacked (the
// board scrolls): the card at the top of each stage's view is remembered as they scroll, and put back at the top
// after the switch.

import { createEffect, createSignal, on, onCleanup, onMount } from "solid-js";

/**
 * After a switch a long list goes on measuring the cards above the one kept, which moves it again: it is put back
 * until it has stayed in place this many frames, for no more than `MOST_FRAMES`.
 */
const STILL_FRAMES = 6;
const MOST_FRAMES = 30;

/** Screen pixels to a layout pixel: a pane zoomed with CSS `zoom` reports rectangles in screen pixels. */
function zoomOf(el: HTMLElement): number {
    const z = el.offsetHeight > 0 ? el.getBoundingClientRect().height / el.offsetHeight : 1;
    return Number.isFinite(z) && z > 0 ? z : 1;
}

/** Where a stage's cards start to be seen: below its list's top, or, stacked, below the bar and its stuck header. */
function viewTop(scroller: HTMLElement, section: Element, board: HTMLElement): number {
    const top = scroller.getBoundingClientRect().top;
    if (scroller !== board) return top;
    const bar = parseFloat(board.style.getPropertyValue("--kanban-bar-h")) || 0;
    const head = section.querySelector(":scope > .kanban-column__head")?.getBoundingClientRect().height ?? 0;
    return top + bar * zoomOf(board) + head;
}

/** The first card in `scroller`'s view, and the stage it is in. */
function topCard(scroller: HTMLElement, board: HTMLElement): [stage: string, id: string] | undefined {
    for (const card of scroller.querySelectorAll<HTMLElement>("[data-task]")) {
        const section = card.closest<HTMLElement>("section[data-stage-id]");
        if (!section) continue;
        if (card.getBoundingClientRect().bottom > viewTop(scroller, section, board) + 1) {
            return [section.dataset.stageId!, card.dataset.task!];
        }
    }
}

/** Scrolls so that each card of `wanted` (by stage) is at the top of its view; true if anything had to move. */
function place(board: HTMLElement, narrow: boolean, wanted: ReadonlyMap<string, string>): boolean {
    let moved = false;
    for (const [stage, id] of wanted) {
        const section = board.querySelector(`section[data-stage-id="${CSS.escape(stage)}"]`);
        const card = section?.querySelector<HTMLElement>(`[data-task="${CSS.escape(id)}"]`);
        const scroller = narrow ? board : card?.closest<HTMLElement>(".kanban-column__list");
        if (!section || !card || !scroller) continue;
        const off = (card.getBoundingClientRect().top - viewTop(scroller, section, board)) / zoomOf(scroller);
        if (Math.abs(off) < 1) continue;
        scroller.scrollTop += off;
        moved = true;
    }
    return moved;
}

/**
 * Keeps the person's place on `board` when `narrow` changes. Returns, by stage, the card its lists must draw wherever
 * the view is while it is being put back (a long list draws only the cards near the view).
 */
export function useKeptTopCard(board: () => HTMLElement | undefined, narrow: () => boolean): (stage: string) => string | undefined {
    const tops = new Map<string, string>();
    /** The stage the person scrolled last: the one a stacked board shows. */
    let last: string | undefined;
    // While a switch is being put right, the scrolls are the page's own, not the person's.
    let settling = false;
    let frame = 0;
    const [kept, setKept] = createSignal<ReadonlyMap<string, string>>(new Map());

    const onScroll = (e: Event) => {
        const el = board();
        const scroller = e.target;
        if (settling || frame || !el || !(scroller instanceof HTMLElement) || !el.contains(scroller)) return;
        frame = requestAnimationFrame(() => {
            frame = 0;
            if (settling) return;
            const at = topCard(scroller, el);
            if (!at) return;
            last = at[0];
            tops.set(...at);
        });
    };

    const restore = (stacked: boolean) => {
        const el = board();
        const wanted = new Map(stacked ? (last ? [[last, tops.get(last)!]] : []) : tops);
        if (!el || wanted.size === 0) return;
        cancelAnimationFrame(frame);
        settling = true;
        setKept(wanted);
        let frames = 0;
        let still = 0;
        const settle = () => {
            still = place(el, stacked, wanted) ? 0 : still + 1;
            if (still < STILL_FRAMES && ++frames < MOST_FRAMES) {
                frame = requestAnimationFrame(settle);
                return;
            }
            frame = 0;
            settling = false;
            setKept(new Map());
        };
        frame = requestAnimationFrame(settle);
    };

    createEffect(on(narrow, restore, { defer: true }));
    onMount(() => {
        // A scroll event does not bubble, so the capture phase sees the scroll of whatever holds the cards.
        document.addEventListener("scroll", onScroll, { capture: true, passive: true });
        onCleanup(() => {
            document.removeEventListener("scroll", onScroll, { capture: true });
            cancelAnimationFrame(frame);
        });
    });
    return (stage) => kept().get(stage);
}
