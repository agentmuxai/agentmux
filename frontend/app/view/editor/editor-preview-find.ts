// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Find in the Editor's rendered Markdown preview. It reuses the agent pane's find: the same bar (AgentSearchBar), the
 * same word finder and the same CSS Custom Highlight API buckets (view/agent/search/search-highlights.ts), so the
 * current match is the strong amber on its words and the others the light wash, in every theme. The preview is one
 * document in the page, so the matches are the query's occurrences in its text, counted and stepped in reading order.
 * The current one is scrolled to the middle of the preview (a closed `<details>` around it is opened first). A change
 * of chrome zoom, of the Editor's own zoom, or of the preview's box brings that match back to the middle. A change of
 * the document under the bar looks again and keeps the place, and does not scroll. Where `CSS.highlights` is missing
 * nothing is painted, but the count and the scroll still work. In the source view the code editor's own find stays
 * (editor-commands.ts).
 */

import { createEffect, createSignal, on, onCleanup, type Accessor, type Setter } from "solid-js";
import { chromeZoomAtom } from "@/app/store/chrome-zoom";
import { findRanges, paintRanges } from "@/app/view/agent/search/search-highlights";

/** The preview counts and paints at most this many matches. */
export const PREVIEW_MAX_MATCHES = 5000;

export interface PreviewFind {
    /** The bar is showing. */
    visible: Accessor<boolean>;
    /** 0-based place of the current match; -1 when none. */
    index: Accessor<number>;
    count: Accessor<number>;
    /** The preview's content element, where the words are looked for; undefined when no preview is drawn. */
    setContent: (el: HTMLElement | undefined) => void;
    /** Show the bar, or, when it is showing, put the caret back in its field. */
    open: () => void;
    /** Hide the bar and take the highlights back. `quiet` leaves the keyboard where it is. */
    close: (quiet?: boolean) => void;
    search: (query: string) => void;
    next: () => void;
    prev: () => void;
    /** The bar's wrapper, for putting the caret back in its field. */
    setBar: (el: HTMLElement | undefined) => void;
    /** The Editor column's zoom. A change of it, like chrome zoom, brings the current match back. */
    followZoom: (zoom: Accessor<number>) => void;
}

/** The ranges painted for the current query, and how to take them off. */
interface PaintedRanges {
    ranges: Range[];
    release: Array<() => void>;
}

function unpaint(painted: PaintedRanges): void {
    for (const stop of painted.release) stop();
    painted.release = [];
}

function paintAt(painted: PaintedRanges, current: number): void {
    unpaint(painted);
    if (painted.ranges.length === 0) return;
    painted.release.push(paintRanges(painted.ranges.filter((_, i) => i !== current), false));
    if (current >= 0) painted.release.push(paintRanges([painted.ranges[current]], true));
}

/** Instant, not smooth: nothing moves on its own for a person who asked the system to hold still. */
function revealRange(range: Range | undefined): void {
    if (!range) return;
    openAncestors(range.startContainer);
    range.startContainer.parentElement?.scrollIntoView({ block: "center", inline: "nearest", behavior: "auto" });
}

function scanInto(painted: PaintedRanges, el: HTMLElement, needle: string, setCount: Setter<number>): void {
    painted.ranges = needle ? findRanges(el, needle, PREVIEW_MAX_MATCHES) : [];
    setCount(painted.ranges.length);
}

/**
 * A new query or a new preview looks again, starts at the first match and shows it. A document change under the bar
 * looks again, keeps the place, and does not scroll.
 */
function watchPreviewQuery(
    content: Accessor<HTMLElement | undefined>,
    visible: Accessor<boolean>,
    query: Accessor<string>,
    index: Accessor<number>,
    setIndex: Setter<number>,
    setCount: Setter<number>,
    painted: PaintedRanges
): void {
    createEffect(() => {
        const el = content();
        const needle = visible() ? query().toLowerCase() : "";
        if (!el || !needle) {
            painted.ranges = [];
            setCount(0);
            setIndex(-1);
            unpaint(painted);
            return;
        }
        scanInto(painted, el, needle, setCount);
        const first = painted.ranges.length > 0 ? 0 : -1;
        setIndex(first);
        paintAt(painted, first);
        revealRange(painted.ranges[0]);

        onCleanup(
            onDocumentChange(el, () => {
                scanInto(painted, el, needle, setCount);
                const kept = painted.ranges.length === 0 ? -1 : Math.min(Math.max(index(), 0), painted.ranges.length - 1);
                setIndex(kept);
                paintAt(painted, kept);
            })
        );
        onCleanup(() => unpaint(painted));
    });
}

/**
 * Zoom scales the preview and leaves the scroll where it was. The first value, when the bar opens, is skipped: the
 * search already centred the match.
 */
function watchPreviewZoom(
    visible: Accessor<boolean>,
    query: Accessor<string>,
    content: Accessor<HTMLElement | undefined>,
    paneZoom: Accessor<Accessor<number>>,
    index: Accessor<number>,
    painted: PaintedRanges
): void {
    createEffect(
        on(
            () => {
                if (!visible() || !query() || !content()) return undefined;
                return [chromeZoomAtom(), paneZoom()()] as const;
            },
            (next, prev) => {
                if (!next || !prev || (next[0] === prev[0] && next[1] === prev[1])) return;
                const at = index();
                if (at >= 0) revealRange(painted.ranges[at]);
            },
            { defer: true }
        )
    );
}

/** A resize of the preview's own box recentres the match. The document growing inside that box does not. */
function watchPreviewBox(
    visible: Accessor<boolean>,
    query: Accessor<string>,
    content: Accessor<HTMLElement | undefined>,
    index: Accessor<number>,
    painted: PaintedRanges
): void {
    createEffect(() => {
        const el = content();
        if (!el || !visible() || !query() || typeof ResizeObserver === "undefined") return;
        let width = el.clientWidth;
        let height = el.clientHeight;
        const observer = new ResizeObserver(() => {
            const nextWidth = el.clientWidth;
            const nextHeight = el.clientHeight;
            if (nextWidth === width && nextHeight === height) return;
            width = nextWidth;
            height = nextHeight;
            const at = index();
            if (at >= 0) revealRange(painted.ranges[at]);
        });
        observer.observe(el);
        onCleanup(() => observer.disconnect());
    });
}

/** A closed `<details>` around `node` is opened, so a match inside it can be seen. */
function openAncestors(node: Node): void {
    for (let el: Element | null = node.parentElement; el; el = el.parentElement) {
        if (el instanceof HTMLDetailsElement && !el.open) el.open = true;
    }
}

/** `onChange` runs on the next frame after anything under `el` changes, once for a burst; the returned function stops it. */
function onDocumentChange(el: HTMLElement, onChange: () => void): () => void {
    let frame = 0;
    const observer = new MutationObserver(() => {
        if (frame) return;
        frame = requestAnimationFrame(() => {
            frame = 0;
            onChange();
        });
    });
    observer.observe(el, { childList: true, subtree: true, characterData: true });
    return () => {
        observer.disconnect();
        if (frame) cancelAnimationFrame(frame);
    };
}

/**
 * The find state of one Editor pane. Closing the bar with Esc or its button puts the keyboard back in the preview (its
 * content element takes focus from code), also in the split view where the source is the other place it could go.
 */
export function createPreviewFind(zoom?: Accessor<number>): PreviewFind {
    const [visible, setVisible] = createSignal(false);
    const [query, setQuery] = createSignal("");
    const [index, setIndex] = createSignal(-1);
    const [count, setCount] = createSignal(0);
    const [content, setContent] = createSignal<HTMLElement>();
    // The Editor column's zoom. `() => 1` until the view passes its own.
    const [paneZoom, setPaneZoom] = createSignal<Accessor<number>>(zoom ?? (() => 1));
    let bar: HTMLElement | undefined;
    const painted: PaintedRanges = { ranges: [], release: [] };

    watchPreviewQuery(content, visible, query, index, setIndex, setCount, painted);
    watchPreviewZoom(visible, query, content, paneZoom, index, painted);
    watchPreviewBox(visible, query, content, index, painted);

    // A step moves the current match; a rescan keeps its place and says nothing here.
    const step = (by: 1 | -1) => {
        const n = painted.ranges.length;
        if (n === 0) return;
        const to = (Math.max(index(), 0) + by + n) % n;
        setIndex(to);
        paintAt(painted, to);
        revealRange(painted.ranges[to]);
    };

    createEffect(on(visible, (v) => v || setQuery("")));
    onCleanup(() => unpaint(painted));

    return {
        visible,
        index,
        count,
        setContent: (el) => setContent(el),
        open: () => {
            if (visible()) bar?.querySelector<HTMLInputElement>(".agent-search-input")?.select();
            else setVisible(true);
        },
        close: (quiet) => {
            if (!visible()) return;
            setVisible(false);
            if (!quiet) content()?.focus({ preventScroll: true });
        },
        search: setQuery,
        next: () => step(1),
        prev: () => step(-1),
        setBar: (el) => {
            bar = el;
        },
        // `zoom` is itself a function, so the setter must not take it as an updater.
        followZoom: (zoom) => setPaneZoom(() => zoom),
    };
}
