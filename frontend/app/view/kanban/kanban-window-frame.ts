// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The page work of every windowed card list (kanban-window.tsx), run together in one frame: all that reads the page,
// then all that writes it. Each list reading and writing in a frame callback of its own made the browser lay the whole
// board out again for every list, and a large board froze for seconds after its pane was resized.

/** Reads the page and returns what to write. */
export type ReadView = () => (() => void) | undefined;

/** A card to leave where it is in the view: its place before the lists change. */
export interface KeptCard {
    scroller: HTMLElement;
    el: HTMLElement;
    /** Its top, in screen pixels. */
    top: number;
    /** Screen pixels to a layout pixel. */
    zoom: number;
}

export interface Relayout {
    /** The first card in the list's view, read before anything changes. */
    kept: () => KeptCard | undefined;
    /** Lays the list out again. */
    apply: () => void;
}

const views = new Set<ReadView>();
const relayouts = new Set<Relayout>();
const mounted = new Set<ReadView>();
let asked = false;

function ask(): void {
    if (asked) return;
    asked = true;
    requestAnimationFrame(flush);
}

/**
 * A list's first view. It is read before the board is painted, so no frame shows the list short, and the lists
 * that mount together share that read.
 */
export function queueFirstView(read: ReadView): void {
    if (mounted.size === 0) queueMicrotask(flushMounted);
    mounted.add(read);
}

function flushMounted(): void {
    const writes = [...mounted].map((read) => read());
    mounted.clear();
    for (const write of writes) write?.();
}

/** Reads and then writes a list's view in the next frame, once however often it is asked. */
export function queueView(read: ReadView): void {
    views.add(read);
    ask();
}

/** Lays a list out again in the next frame, once however often it is asked. */
export function queueRelayout(relayout: Relayout): void {
    relayouts.add(relayout);
    ask();
}

/** A list that is gone has nothing left to do. */
export function dropWork(read: ReadView, relayout: Relayout): void {
    mounted.delete(read);
    views.delete(read);
    relayouts.delete(relayout);
}

function flush(): void {
    asked = false;
    const reads = [...views];
    const lists = [...relayouts];
    views.clear();
    relayouts.clear();

    const writes = reads.map((read) => read());
    // Lists that share a scroller get one correction, by the card highest in its view: that keeps still what the
    // person is looking at, whichever lists above it changed height.
    const kept = new Map<HTMLElement, KeptCard>();
    for (const list of lists) {
        const card = list.kept();
        if (card && !(kept.get(card.scroller)?.top! <= card.top)) kept.set(card.scroller, card);
    }

    for (const write of writes) write?.();
    for (const list of lists) list.apply();

    const moves: [HTMLElement, number][] = [];
    for (const { scroller, el, top, zoom } of kept.values()) {
        if (el.isConnected) moves.push([scroller, (el.getBoundingClientRect().top - top) / zoom]);
    }
    for (const [scroller, moved] of moves) if (Math.abs(moved) >= 1) scroller.scrollTop += moved;
}
