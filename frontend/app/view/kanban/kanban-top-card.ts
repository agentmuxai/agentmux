// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The person's place on the board when its columns change width: the card at the top of each stage's view is
// remembered as they scroll. When a column only gets wider or narrower, the card goes back to where it stood in the
// view. Across the switch between columns side by side (each scrolls) and stacked (the board scrolls), it goes to
// the top.

import { createEffect, createSignal, on, onCleanup, onMount } from "solid-js";

/**
 * After a switch a long list goes on measuring the cards above the one kept, which moves it again, as does a pane
 * still being dragged: the card is put back until it has stayed in place this many frames at one width, for no more
 * than `MOST_FRAMES` at that width.
 */
const STILL_FRAMES = 12;
const MOST_FRAMES = 40;
/** The top card is looked for once the scrolling has been still this long: it is wanted only at a resize. */
const IDLE_MS = 100;
/** A scroll waiting to be looked at is the person's if their wheel, pointer, touch or key was on it this lately. */
const HAND_MS = 500;
const HAND_EVENTS = ["wheel", "pointerdown", "touchstart", "keydown"] as const;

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

/** Where a card stood: its top against the top of its view, and its height, both in layout pixels. */
type Spot = { off: number; height: number };
/** By stage. `null`: the view was at its start, and stays there. No entry: the card goes to the top. */
type Spots = ReadonlyMap<string, Spot | null>;

function spotOf(card: HTMLElement, scroller: HTMLElement, board: HTMLElement): Spot {
    const zoom = zoomOf(scroller);
    const rect = card.getBoundingClientRect();
    const top = viewTop(scroller, card.closest("section[data-stage-id]")!, board);
    return { off: (rect.top - top) / zoom, height: rect.height / zoom };
}

/**
 * The card highest in `scroller`'s view, and the stage it is in. Highest as drawn, not first in the page: the
 * stacked board draws Needs you above stages that come before it.
 */
function topCard(scroller: HTMLElement, board: HTMLElement): [stage: string, id: string, card: HTMLElement] | undefined {
    let found: [stage: string, id: string, card: HTMLElement] | undefined;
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
        found = [section.dataset.stageId!, card.dataset.task!, card];
    }
    return found;
}

/**
 * Scrolls so that each card of `wanted` (by stage, the last scrolled last) stands at its spot in its view; true if
 * anything had to move. A stacked board has one view: it shows the last scrolled stage whose card is drawn, so a stage
 * folded there gives way to the one scrolled before it.
 */
function place(board: HTMLElement, narrow: boolean, wanted: ReadonlyMap<string, string>, spots: Spots): boolean {
    let moved = false;
    for (const [stage, id] of narrow ? [...wanted].reverse() : wanted) {
        const section = board.querySelector(`section[data-stage-id="${CSS.escape(stage)}"]`);
        const card = section?.querySelector<HTMLElement>(`[data-task="${CSS.escape(id)}"]`);
        const scroller = narrow ? board : card?.closest<HTMLElement>(".kanban-column__list");
        if (!section || !card || !scroller) continue;
        const spot = spots.get(stage);
        if (spot !== null) {
            const zoom = zoomOf(scroller);
            const rect = card.getBoundingClientRect();
            // A card partly above the view keeps the same part of it there, whatever height it is now.
            const target = !spot ? 0 : spot.off < 0 ? (spot.off / spot.height) * (rect.height / zoom) : spot.off;
            const off = (rect.top - viewTop(scroller, section, board)) / zoom - target;
            if (Math.abs(off) >= 1) {
                scroller.scrollTop += off;
                moved = true;
            }
        }
        if (narrow) break;
    }
    return moved;
}

/**
 * Runs `put` before the new layout is first painted, then each frame until it moves nothing. `laidOut` says the layout
 * is already the new one (the caller is a resize observer). Calls `done` then; returns a function that stops it.
 */
function settle(board: HTMLElement, put: () => boolean, laidOut: boolean, done: () => void): () => void {
    // An observer made now is told of its target after the ones already watching have acted on this switch (the
    // section bar sets its height in one) and still before the paint.
    const observer = laidOut ? undefined : new ResizeObserver(() => put());
    let width = board.clientWidth;
    let frames = 0;
    let still = 0;
    const step = () => {
        const moved = put();
        if (board.clientWidth !== width) {
            width = board.clientWidth;
            frames = still = 0;
        } else {
            still = moved ? 0 : still + 1;
            frames++;
        }
        if (still < STILL_FRAMES && frames < MOST_FRAMES) frame = requestAnimationFrame(step);
        else {
            observer?.disconnect();
            done();
        }
    };
    if (laidOut) put();
    observer?.observe(board);
    let frame = requestAnimationFrame(step);
    return () => {
        observer?.disconnect();
        cancelAnimationFrame(frame);
    };
}

/**
 * Keeps the person's place on `board` when `narrow` changes, and when a column they scrolled changes width. Returns, by stage, the card its lists must draw wherever
 * the view is while it is being put back (a long list draws only the cards near the view).
 */
export function useKeptTopCard(board: () => HTMLElement | undefined, narrow: () => boolean): (stage: string) => string | undefined {
    /** The top card of each stage the person has scrolled, the last scrolled last. */
    const tops = new Map<string, string>();
    const spots = new Map<string, Spot | null>();
    /** The width each looked-at scroller had. */
    const widths = new Map<HTMLElement, number>();
    let watch: ResizeObserver | undefined;
    /** What has scrolled and not been looked at, the last scrolled last. */
    const scrolled = new Set<HTMLElement>();
    let idle: ReturnType<typeof setTimeout> | undefined;
    // Set while a resize is being put right: the scrolls then are the page's own, until the person's hand is on the board.
    let stop: (() => void) | undefined;
    /** The stages being put back after a width change; none named: all of them, after a switch of layouts. */
    let putting: ReadonlySet<string> | undefined;
    let hand: { at: number; on: Node } | undefined;
    const [kept, setKept] = createSignal<ReadonlyMap<string, string>>(new Map());

    const forget = () => {
        clearTimeout(idle);
        scrolled.clear();
    };
    const watched = (scroller: HTMLElement) => {
        if (!widths.has(scroller)) watch?.observe(scroller);
        widths.set(scroller, scroller.clientWidth);
    };
    const look = () => {
        const el = board();
        for (const scroller of el ? scrolled : []) {
            // A new width nothing has put right yet (a hidden or barely painted board is told late): where it
            // stands now is the layout's doing, such as a reset to the start, not the person's.
            const width = widths.get(scroller);
            if (width !== undefined && scroller.clientWidth !== width) continue;
            const at = topCard(scroller, el!);
            if (!at) continue;
            const [stage, id, card] = at;
            tops.delete(stage);
            tops.set(stage, id);
            spots.set(stage, scroller.scrollTop < 1 ? null : spotOf(card, scroller, el!));
            watched(scroller);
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
    /** The person takes over: what is being put back is left where it is now, and their scrolls count again. */
    const onHand = (e: Event) => {
        const el = board();
        if (!el || !(e.target instanceof Node) || !el.contains(e.target)) return;
        hand = { at: Date.now(), on: e.target };
        if (!stop) return;
        stop();
        stop = undefined;
        setKept(new Map());
    };
    /** `only`: the layout is the same one and these stages' cards go back to their spots; else all go to the top. */
    const restore = (stacked: boolean, only?: ReadonlySet<string>) => {
        const el = board();
        // `narrow` follows the layout, so the old one is gone: a look not yet taken is dropped, the last one stands.
        halt();
        if (!el || tops.size === 0) return;
        if (!only) spots.clear();
        const wanted = new Map([...tops].filter(([stage]) => !only || only.has(stage)));
        if (wanted.size === 0) return;
        putting = only;
        setKept(wanted);
        const put = () => place(el, stacked, wanted, spots);
        stop = settle(el, put, !!only, () => {
            stop = undefined;
            setKept(new Map());
            // What was put back is watched from now on, as what was looked at is: a later width puts it back too.
            for (const stage of wanted.keys()) {
                const list = el.querySelector<HTMLElement>(`section[data-stage-id="${CSS.escape(stage)}"] .kanban-column__list`);
                const scroller = stacked ? el : list;
                if (scroller) watched(scroller);
            }
        });
    };

    const widthChanged = () => {
        const el = board();
        const moved: HTMLElement[] = [];
        for (const [scroller, width] of widths) {
            if (!scroller.isConnected) {
                widths.delete(scroller);
                watch?.unobserve(scroller);
            } else if (scroller.clientWidth > 0 && scroller.clientWidth !== width) {
                // No width: not laid out, so there is nothing to put back.
                const theirs = scrolled.has(scroller) && !!hand && Date.now() - hand.at < HAND_MS && scroller.contains(hand.on);
                // Their scroll under way is where they want to be: noted as it stands, and not put back.
                if (theirs) widths.set(scroller, scroller.clientWidth);
                else moved.push(scroller);
            }
        }
        if (!el || moved.length === 0) return;
        // Scrolls still waiting on columns that have not changed are noted first: putting back drops what waits.
        look();
        const stages = new Set<string>();
        for (const scroller of moved) {
            widths.set(scroller, scroller.clientWidth);
            // Stacked, the board is the one view of every stage; side by side it only scrolls sideways.
            if (scroller === el) {
                if (narrow()) for (const stage of tops.keys()) stages.add(stage);
            } else {
                const stage = scroller.closest<HTMLElement>("section[data-stage-id]")?.dataset.stageId;
                if (stage) stages.add(stage);
            }
        }
        if (stages.size === 0) return;
        if (stop) {
            // What is being put back already follows the width, frame by frame; only a stage it lacks starts it again.
            if (!putting || [...stages].every((stage) => putting!.has(stage))) return;
            for (const stage of putting) stages.add(stage);
        }
        restore(narrow(), stages);
    };

    createEffect(on(narrow, (stacked) => restore(stacked), { defer: true }));
    onMount(() => {
        // A scroll event does not bubble, so the capture phase sees the scroll of whatever holds the cards.
        document.addEventListener("scroll", onScroll, { capture: true, passive: true });
        for (const type of HAND_EVENTS) document.addEventListener(type, onHand, { capture: true, passive: true });
        watch = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(widthChanged);
        onCleanup(() => {
            watch?.disconnect();
            document.removeEventListener("scroll", onScroll, { capture: true });
            for (const type of HAND_EVENTS) document.removeEventListener(type, onHand, { capture: true });
            halt();
        });
    });
    return (stage) => kept().get(stage);
}
