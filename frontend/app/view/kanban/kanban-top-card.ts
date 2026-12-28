// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The person's place on the board across the switch between columns side by side (each scrolls) and stacked (the
// board scrolls): the card at the top of each stage's view is remembered as they scroll, and put back at the top
// after the switch.

import { createEffect, createSignal, on, onCleanup, onMount } from "solid-js";

/**
 * After a switch a long list goes on measuring the cards above the one kept, which moves it again, as does a pane
 * still being dragged: the card is put back until it has stayed in place this many frames at one width, for no more
 * than `MOST_FRAMES` at that width.
 */
const STILL_FRAMES = 12;
const MOST_FRAMES = 40;
/** The top card is looked for once the scrolling has been still this long: it is wanted only at a switch. */
const IDLE_MS = 100;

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

/**
 * The card highest in `scroller`'s view, and the stage it is in. Highest as drawn, not first in the page: the
 * stacked board draws Needs you above stages that come before it.
 */
function topCard(scroller: HTMLElement, board: HTMLElement): [stage: string, id: string] | undefined {
    let found: [stage: string, id: string] | undefined;
    let highest = Infinity;
    const viewTops = new Map<Element, number>();
    for (const card of scroller.querySelectorAll<HTMLElement>("[data-task]")) {
        const section = card.closest<HTMLElement>("section[data-stage-id]");
        if (!section) continue;
        const rect = card.getBoundingClientRect();
        if (rect.top >= highest) continue;
        let top = viewTops.get(section);
        if (top === undefined) viewTops.set(section, (top = viewTop(scroller, section, board)));
        if (rect.bottom <= top + 1) continue;
        highest = rect.top;
        found = [section.dataset.stageId!, card.dataset.task!];
    }
    return found;
}

/**
 * Scrolls so that each card of `wanted` (by stage, the last scrolled last) is at the top of its view; true if anything
 * had to move. A stacked board has one view: it shows the last scrolled stage whose card is drawn, so a stage folded
 * there gives way to the one scrolled before it.
 */
function place(board: HTMLElement, narrow: boolean, wanted: ReadonlyMap<string, string>): boolean {
    let moved = false;
    for (const [stage, id] of narrow ? [...wanted].reverse() : wanted) {
        const section = board.querySelector(`section[data-stage-id="${CSS.escape(stage)}"]`);
        const card = section?.querySelector<HTMLElement>(`[data-task="${CSS.escape(id)}"]`);
        const scroller = narrow ? board : card?.closest<HTMLElement>(".kanban-column__list");
        if (!section || !card || !scroller) continue;
        const off = (card.getBoundingClientRect().top - viewTop(scroller, section, board)) / zoomOf(scroller);
        if (Math.abs(off) >= 1) {
            scroller.scrollTop += off;
            moved = true;
        }
        if (narrow) break;
    }
    return moved;
}

/**
 * Puts the `wanted` cards at the top: before the switched layout is first painted, then each frame until they stay.
 * Calls `done` then; returns a function that stops it.
 */
function settle(board: HTMLElement, narrow: boolean, wanted: ReadonlyMap<string, string>, done: () => void): () => void {
    // An observer made now is told of its target after the ones already watching have acted on this switch (the
    // section bar sets its height in one) and still before the paint.
    const observer = new ResizeObserver(() => place(board, narrow, wanted));
    let width = board.clientWidth;
    let frames = 0;
    let still = 0;
    const step = () => {
        const moved = place(board, narrow, wanted);
        if (board.clientWidth !== width) {
            width = board.clientWidth;
            frames = still = 0;
        } else {
            still = moved ? 0 : still + 1;
            frames++;
        }
        if (still < STILL_FRAMES && frames < MOST_FRAMES) frame = requestAnimationFrame(step);
        else {
            observer.disconnect();
            done();
        }
    };
    observer.observe(board);
    let frame = requestAnimationFrame(step);
    return () => {
        observer.disconnect();
        cancelAnimationFrame(frame);
    };
}

/**
 * Keeps the person's place on `board` when `narrow` changes. Returns, by stage, the card its lists must draw wherever
 * the view is while it is being put back (a long list draws only the cards near the view).
 */
export function useKeptTopCard(board: () => HTMLElement | undefined, narrow: () => boolean): (stage: string) => string | undefined {
    /** The top card of each stage the person has scrolled, the last scrolled last. */
    const tops = new Map<string, string>();
    /** What has scrolled and not been looked at, the last scrolled last. */
    const scrolled = new Set<HTMLElement>();
    let idle: ReturnType<typeof setTimeout> | undefined;
    // Set while a switch is being put right: the scrolls then are the page's own, not the person's.
    let stop: (() => void) | undefined;
    const [kept, setKept] = createSignal<ReadonlyMap<string, string>>(new Map());

    const forget = () => {
        clearTimeout(idle);
        scrolled.clear();
    };
    const look = () => {
        const el = board();
        for (const scroller of el ? scrolled : []) {
            const at = topCard(scroller, el!);
            if (!at) continue;
            tops.delete(at[0]);
            tops.set(...at);
        }
        scrolled.clear();
    };
    const onScroll = (e: Event) => {
        const el = board();
        const scroller = e.target;
        if (stop || !el || !(scroller instanceof HTMLElement) || !el.contains(scroller)) return;
        // Side by side the columns scroll, and the board itself only sideways; stacked, the board does the scrolling.
        if (narrow() ? scroller !== el : !scroller.classList.contains("kanban-column__list")) return;
        scrolled.delete(scroller);
        scrolled.add(scroller);
        clearTimeout(idle);
        idle = setTimeout(look, IDLE_MS);
    };

    const halt = () => {
        forget();
        stop?.();
        stop = undefined;
    };
    const restore = (stacked: boolean) => {
        const el = board();
        // `narrow` follows the layout, so the old one is gone: a look not yet taken is dropped, the last one stands.
        halt();
        if (!el || tops.size === 0) return;
        const wanted = new Map(tops);
        setKept(wanted);
        stop = settle(el, stacked, wanted, () => {
            stop = undefined;
            setKept(new Map());
        });
    };

    createEffect(on(narrow, restore, { defer: true }));
    onMount(() => {
        // A scroll event does not bubble, so the capture phase sees the scroll of whatever holds the cards.
        document.addEventListener("scroll", onScroll, { capture: true, passive: true });
        onCleanup(() => {
            document.removeEventListener("scroll", onScroll, { capture: true });
            halt();
        });
    });
    return (stage) => kept().get(stage);
}
