// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The words a search finds, painted with the CSS Custom Highlight API (SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE_2026_11_06
 * §4.4): `agent-search` for every occurrence in a mounted matching row and `agent-search-current` for those in the
 * current row, coloured in styles/_search.scss. A mounted row walks its text nodes after it renders and on every change
 * to them, finds the query with the same fold as the index (`toLowerCase`), and takes its ranges back when it
 * unmounts or the query changes. Moving the pane's leaf (maximize, then restore) does not remount the row and does
 * not change the row's own parent, so a change anywhere up the ancestor chain paints the words again. A match that
 * spans nodes (a word split by emphasis) is not painted; the row is still counted and current. Where `CSS.highlights`
 * is missing nothing is painted and the row treatment stands alone.
 */

import { createEffect, onCleanup, untrack } from "solid-js";
import { afterTwoFrames } from "../../../util/after-two-frames";
import type { SearchPaint } from "./search-paint";
import { countOccurrences } from "./transcript-index";

export const HIGHLIGHT_ALL = "agent-search";
export const HIGHLIGHT_CURRENT = "agent-search-current";
/** A row paints at most this many words; the rest of a very long one is still counted by the index. */
export const MAX_RANGES_PER_ROW = 500;

/** The page's highlight registry, or null where the API is missing (looked up each time so a test can stub it). */
function registry(): HighlightRegistry | null {
    return typeof CSS !== "undefined" && CSS.highlights && typeof Highlight !== "undefined" ? CSS.highlights : null;
}

function bucket(reg: HighlightRegistry, name: string): Highlight {
    let found = reg.get(name);
    if (!found) {
        found = new Highlight();
        reg.set(name, found);
    }
    return found;
}

/** The ranges of `needle` (already folded) in the text nodes under `root`, at most `limit` of them. */
export function findRanges(root: HTMLElement, needle: string, limit: number = MAX_RANGES_PER_ROW): Range[] {
    const ranges: Range[] = [];
    if (!needle) return ranges;
    const walker = root.ownerDocument.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node && ranges.length < limit; node = walker.nextNode()) {
        const text = (node as Text).data;
        const folded = text.toLowerCase();
        // A fold that changes the length (a few letters do) would put the offsets in the wrong place.
        if (folded.length !== text.length) continue;
        for (let at = folded.indexOf(needle); at >= 0 && ranges.length < limit; at = folded.indexOf(needle, at + needle.length)) {
            const range = root.ownerDocument.createRange();
            range.setStart(node, at);
            range.setEnd(node, at + needle.length);
            ranges.push(range);
        }
    }
    return ranges;
}

/** The range of the `occurrence`-th (0-based) match of `needle` under `root`, in the same text-node scan as `findRanges`. */
export function findRangeAt(root: HTMLElement, needle: string, occurrence: number): Range | null {
    if (!needle || occurrence < 0) return null;
    let seen = 0;
    const walker = root.ownerDocument.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        const text = (node as Text).data;
        const folded = text.toLowerCase();
        if (folded.length !== text.length) continue;
        for (let at = folded.indexOf(needle); at >= 0; at = folded.indexOf(needle, at + needle.length)) {
            if (seen === occurrence) {
                const range = root.ownerDocument.createRange();
                range.setStart(node, at);
                range.setEnd(node, at + needle.length);
                return range;
            }
            seen++;
        }
    }
    return null;
}

/** Paint `ranges` as the all-words or the current-row highlight; the returned function takes them back. */
export function paintRanges(ranges: Range[], current: boolean): () => void {
    const reg = registry();
    if (!reg || ranges.length === 0) return () => {};
    const set = bucket(reg, current ? HIGHLIGHT_CURRENT : HIGHLIGHT_ALL);
    for (const r of ranges) set.add(r);
    return () => {
        for (const r of ranges) set.delete(r);
    };
}

/** What a row shows now, folded as the index folds it: text a closed section does not draw is not in it. */
function shownText(el: HTMLElement): string {
    return (el.innerText ?? el.textContent ?? "").toLowerCase();
}

/** How a row opens and closes, for the search to reach a match inside it. */
export interface RowDisclosureControls {
    /** The row has a part that is shut and a click or key that opens it. */
    canOpen: () => boolean;
    /** The part is open now. */
    isOpen: () => boolean;
    /** Flip it, as the row's own header click does. */
    toggle: () => void;
}

/**
 * Bring the current occurrence in sight (the query found it in the row's text, which a shut tool or section does not
 * draw). When the row is the one the search is on and its visible text holds at most `currentOffset` occurrences of
 * the query, open it as the person would; the row folds back when the search moves on. A match that is still not
 * shown (a row that cannot be opened to it) is said to the bar, which says so beside the count rather than leave the
 * jump on nothing.
 */
export function createCurrentMatchReveal(root: () => HTMLElement | undefined, paint: SearchPaint, nodeId: () => string, row: RowDisclosureControls): void {
    let opened = false;
    /** Close the row the search opened, when it is no longer the row/query the search is on. */
    const closeOpened = (): void => {
        if (!opened) return;
        opened = false;
        if (untrack(row.isOpen)) untrack(row.toggle);
    };
    createEffect(() => {
        const el = root();
        const needle = paint.searched();
        const id = nodeId();
        const current = paint.currentId();
        if (!opened) return;
        if (el && needle && current === id) return;
        closeOpened();
    });
    onCleanup(closeOpened);
    createEffect(() => {
        const el = root();
        const needle = paint.searched();
        const id = nodeId();
        const offset = paint.currentOffset();
        if (!el || !needle || paint.currentId() !== id) return;
        let stale = false;
        const check = (mayOpen: boolean): void => {
            if (stale) return;
            if (countOccurrences(shownText(el), needle) > offset) return paint.reportUnseen(id, false);
            // Read without tracking: opening the row changes the state this effect would otherwise be rerun by.
            if (mayOpen && untrack(row.canOpen) && !untrack(row.isOpen)) {
                opened = true;
                untrack(row.toggle);
                return afterTwoFrames(() => check(false));
            }
            paint.reportUnseen(id, true);
        };
        afterTwoFrames(() => check(true));
        onCleanup(() => {
            stale = true;
            paint.reportUnseen(id, false);
        });
    });
}

/**
 * Keep a mounted row's words painted while it matches. `isMatch` is the row's one boolean; the row's text can change
 * without a signal (markdown renders late, a tool opens), so a change under it repaints on the next frame. Maximize
 * and restore move the pane leaf, an ancestor of the row, and the ranges stop painting, so any change of that chain
 * repaints at once.
 */
export function createRowHighlights(
    root: () => HTMLElement | undefined,
    paint: SearchPaint,
    nodeId: () => string,
    isMatch: () => boolean
): void {
    createEffect(() => {
        const el = root();
        const needle = paint.searched();
        if (!el || !needle || !isMatch() || !registry()) return;
        const current = paint.currentId() === nodeId();
        let release = paintRanges(findRanges(el, needle), current);
        let frame = 0;
        const chainOf = (): Node[] => {
            const next: Node[] = [];
            for (let node: Node | null = el; node; node = node.parentNode) next.push(node);
            return next;
        };
        const sameChain = (a: Node[], b: Node[]) => a.length === b.length && a.every((node, i) => node === b[i]);
        let chain = chainOf();
        const repaint = () => {
            // A text edit may already have a frame waiting. Drop it, or it paints the old query after this effect is gone.
            if (frame) cancelAnimationFrame(frame);
            frame = 0;
            release();
            release = paintRanges(findRanges(el, needle), current);
        };
        const watch = { childList: true, subtree: true, characterData: true } as const;
        const observer = new MutationObserver((records) => {
            const next = chainOf();
            // The leaf moved. The row's own parent is unchanged, and the ranges have collapsed.
            if (!sameChain(chain, next)) {
                chain = next;
                observe();
                repaint();
                return;
            }
            if (records.some((r) => r.target === el || el.contains(r.target)) && !frame) frame = requestAnimationFrame(repaint);
        });
        const observe = () => {
            observer.disconnect();
            observer.observe(el, watch);
            for (const node of chain) {
                if (node.parentNode) observer.observe(node.parentNode, { childList: true });
            }
        };
        observe();
        onCleanup(() => {
            observer.disconnect();
            if (frame) cancelAnimationFrame(frame);
            release();
        });
    });
}
