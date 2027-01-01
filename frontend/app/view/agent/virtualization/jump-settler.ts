// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agent transcript's jump to a row it has not measured yet (SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE_2026_11_06
 * §4.3), wired to the list: where the aim comes from (the layout slice for the virtualised region, the page for
 * the streaming tail) and when the layout is ready. The loop itself is scroll/settle-on-node.ts.
 */

import { snapshot as snapshotLayout, type LayoutView } from "@/app/store/agent-pane-layout-store";
import { onCleanup, type Accessor } from "solid-js";
import { scrollTranscriptTo } from "../scroll/one-way-flow";
import { drawAt } from "./keep-on-screen";
import { scrollPreviewTo } from "../scroll/preview-follow";
import { createNodeSettler, type NodeSettler } from "../scroll/settle-on-node";
import { findRangeAt } from "../search/search-highlights";
import type { ScrollAlign } from "../hooks/useScrollToNode";

/** What the jump reads of the list's props. */
interface JumpProps {
    blockId?: string;
    layoutView?: Accessor<LayoutView | null>;
    zoomFactor?: Accessor<number>;
    viewState: { indexOf: (nodeId: string) => number };
}

/** What the jump reads and holds of the list's state. */
interface JumpHost {
    scrollRef: HTMLDivElement;
    partition: Accessor<{ splitIndex: number }>;
    input: { windowOpen: () => boolean; pointerHeld: () => boolean };
    settleNode: NodeSettler | null;
    jumpToBottom: (reason?: string) => void;
}

/**
 * The layout has seen where the transcript is (its scroll position is the page's, clamped as the page clamps it)
 * and has a height for every row of its window: a jump that holds its aim now has landed, not just not heard yet.
 */
function layoutIsReady(props: JumpProps, s: JumpHost): boolean {
    const state = props.blockId ? snapshotLayout(props.blockId) : null;
    const view = props.layoutView?.();
    if (!state || !view || !s.scrollRef) return true;
    if (Math.abs(state.scrollTop - s.scrollRef.scrollTop) >= 1) return false; // perf:allow-layout-read — a jump the person asked for
    for (let i = view.window.startIndex; i <= view.window.endIndex; i++) {
        const row = view.rows[i];
        if (row && !state.heights.has(row.nodeId)) return false;
    }
    return true;
}

/**
 * The scroll position that centers `range` in `scroller` (unzoomed CSS px). `zoom` is the pane's CSS zoom, which
 * scales the rects `getBoundingClientRect` returns but not scrollTop or clientHeight.
 */
export function scrollTopForRange(scroller: HTMLElement, range: Range, zoom: number): number {
    const box = scroller.getBoundingClientRect();
    const rect = range.getBoundingClientRect();
    const z = zoom > 0 ? zoom : 1;
    const height = rect.height / z;
    const delta = (rect.top - box.top) / z;
    return Math.max(0, scroller.scrollTop + delta - (scroller.clientHeight - height) / 2);
}

/**
 * The top-aligned aim the page can reach now. The browser clamps a write past the end, and a settle that
 * remembered the unclamped aim would take that for landed: while the page is still growing (rows below being
 * measured), the reachable aim moves, so the settle writes again.
 */
export function reachableTop(scroller: HTMLElement, top: number): number {
    const max = scroller.scrollHeight - scroller.clientHeight;
    return Math.max(0, max > 0 ? Math.min(top, max) : top);
}

/** Whether a box scrolls its own overflow vertically. */
function scrollsVertically(el: HTMLElement): boolean {
    const style = getComputedStyle(el);
    const overflow = style.overflowY || style.overflow || "";
    return overflow === "auto" || overflow === "scroll" || overflow === "overlay";
}

/**
 * The nearest scrollable ancestor of `range` inside `row` whose box clips the range, or null when no inner scroller
 * clips it. A tool preview scrolls its output in its own box (`.agent-tool-overlay-log`, `overflow-y: auto`) inside
 * a height-capped panel; the transcript's outer aim cannot reach text clipped there.
 */
function clippedScroller(range: Range, row: HTMLElement): HTMLElement | null {
    const start = range.startContainer;
    let el: Element | null = start.nodeType === Node.ELEMENT_NODE ? (start as Element) : start.parentElement;
    const rect = range.getBoundingClientRect();
    while (el && el !== row) {
        if (el instanceof HTMLElement && el.scrollHeight > el.clientHeight + 1 && scrollsVertically(el)) {
            const box = el.getBoundingClientRect();
            if (rect.top < box.top - 1 || rect.bottom > box.bottom + 1) return el;
        }
        el = el.parentElement;
    }
    return null;
}

/** Both heights come rounded to whole px and the scroll position does not: at a fractional zoom the end is up to this far off. */
const END_ROUNDING_PX = 2;

/** Whether the end of what `scroller` holds is in view. */
export function endIsInView(scroller: HTMLElement): boolean {
    return scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop <= END_ROUNDING_PX; // perf:allow-layout-read — once, as a jump the person asked for lands
}

/**
 * Bring a clipped occurrence into view inside its own scroll container(s) before the transcript aims at it, so the
 * match is visible inside the preview rather than clipped, and the outer aim lands on the row holding it. The inner
 * preview box is moved through scrollPreviewTo, which routes through the preview's follow controller when it has
 * one (detaching its follow first, so a still-streaming preview cannot pin back over the match); the transcript
 * scroll still goes through scrollTranscriptTo.
 */
function revealClippedRange(range: Range, row: HTMLElement, zoom: number): void {
    for (let pass = 0; pass < 4; pass++) {
        const scroller = clippedScroller(range, row);
        if (!scroller) return;
        const top = scrollTopForRange(scroller, range, zoom);
        if (Math.abs(top - scroller.scrollTop) < 0.5) return;
        scrollPreviewTo(scroller, top);
    }
}

/**
 * A jump to a row outside the window aims by the estimate, then re-aims as the rows near it are measured
 * (scroll/settle-on-node.ts). The target is read from the layout slice by node id each frame, so rows that arrive
 * or are measured meanwhile move the aim and not the person's place. With an occurrence offset and a search query,
 * the aim is the occurrence's text range once it is in the DOM (a shut tool row gets opened by the current-match
 * reveal on its own frames); until then, and when the row does not draw that occurrence, the row's center is the aim.
 */
export function createJumpSettler(
    props: JumpProps,
    s: JumpHost,
    searchQuery: () => string = () => ""
): { start: (nodeId: string, occurrence?: number, align?: ScrollAlign) => void } {
    let target = "";
    let targetOccurrence: number | undefined;
    let targetAlign: ScrollAlign = "center";
    const rowAim = (nodeId: string): number | null => {
        if (!s.scrollRef) return null;
        const idx = props.viewState.indexOf(nodeId);
        if (idx >= s.partition().splitIndex) {
            // The streaming tail is drawn outside the virtualiser: its rows sit where the page puts them, after the
            // virtualised region's height, which changes as rows above are measured.
            const el = s.scrollRef.querySelector<HTMLElement>(`[data-node-id="${nodeId}"]`);
            if (!el) return null;
            if (targetAlign !== "center") return reachableTop(s.scrollRef, el.offsetTop); // perf:allow-layout-read — a jump the person asked for, at most a few frames
            return Math.max(0, el.offsetTop - s.scrollRef.clientHeight / 2 + el.clientHeight / 2); // perf:allow-layout-read — a jump the person asked for, at most a few frames
        }
        const row = props.layoutView?.()?.rows[idx];
        if (!row) return null;
        if (targetAlign !== "center") return reachableTop(s.scrollRef, row.start); // perf:allow-layout-read — same
        return Math.max(0, row.start - s.scrollRef.clientHeight / 2 + row.height / 2); // perf:allow-layout-read — same
    };
    const aimAt = (): number | null => {
        if (!s.scrollRef) return null;
        const zoom = props.zoomFactor?.() ?? 1;
        const needle = targetOccurrence != null ? searchQuery() : "";
        if (targetOccurrence != null && needle) {
            const rowEl = s.scrollRef.querySelector<HTMLElement>(`[data-node-id="${target}"]`);
            const range = rowEl ? findRangeAt(rowEl, needle, targetOccurrence) : null;
            if (range && rowEl) {
                revealClippedRange(range, rowEl, zoom);
                // A range that is still clipped (e.g. a preview cap keeps it out of its scroll range) keeps the row
                // centered, so the outer jump never scrolls the tool row itself offscreen for a hidden match.
                if (clippedScroller(range, rowEl)) return rowAim(target);
                return scrollTopForRange(s.scrollRef, range, zoom);
            }
        }
        return rowAim(target);
    };
    s.settleNode = createNodeSettler({
        aim: aimAt,
        write: (top) => {
            if (!s.scrollRef) return;
            scrollTranscriptTo(s.scrollRef, top);
            drawAt(props.blockId, s.scrollRef.scrollTop, s.scrollRef.clientHeight); // perf:allow-layout-read — a jump the person asked for
        },
        userActive: () => s.input.windowOpen() || s.input.pointerHeld(),
        viewKey: () => `${props.zoomFactor?.() ?? 1}:${s.scrollRef?.clientHeight ?? 0}`, // perf:allow-layout-read — same
        ready: () => layoutIsReady(props, s),
        landed: () => {
            if (targetAlign === "latest" && s.scrollRef && endIsInView(s.scrollRef)) s.jumpToBottom("latest-in-view");
        },
        frame: (cb) => requestAnimationFrame(cb),
        cancelFrame: (id) => cancelAnimationFrame(id),
        now: () => performance.now(),
    });
    onCleanup(() => s.settleNode?.cancel());
    return {
        start: (nodeId, occurrence, align) => {
            target = nodeId;
            targetOccurrence = occurrence;
            targetAlign = align ?? "center";
            s.settleNode?.start();
        },
    };
}
