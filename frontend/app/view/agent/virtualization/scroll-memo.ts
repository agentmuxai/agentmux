// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * Where each agent pane was scrolled, kept across a reload of its window.
 * docs/specs/SPEC_RENDERER_RECYCLE_WHEN_IDLE_2026_10_13.md §2 (scroll position).
 *
 * Recorded when the page goes away (`pagehide`, which a reload fires; also
 * `saveScrollMemos`, for the renderer recycle): "at the bottom" for a pane that
 * follows, else the row at the top of the screen and how far the viewport top
 * is past its start. Rows have stable ids (built from their transcript line),
 * so the same row is found after the reload. Restored once, after the pane's
 * history loads: if that row was loaded, it goes back to the same offset;
 * otherwise the pane stays at the bottom. Kept in sessionStorage, like the
 * composer's drafts (../reload-persistence.ts): a reload of the same window,
 * not an app restart.
 */

import { createEffect, onCleanup, untrack, type Accessor } from "solid-js";
import { getBlockMetaKeyAtom } from "@/app/store/block-atom-cache";
import { PLACE_IDLE_LIMIT_MS, registerRecycleBlocker } from "@/app/store/recycle-blockers";
import { registerReloadSaver } from "@/app/store/recycle-savers";
import { readSession, writeSession } from "../reload-persistence";

const KEY = "agentmux:scroll:";

type ScrollMemo = { bottom: true } | { nodeId: string; offsetPx: number };

const capturers = new Map<string, () => ScrollMemo | null>();

/**
 * Where a pane was scrolled up when it went away without the page going (a stack remount, a closed
 * pane): the next pane of the same agent puts it back. Kept by agent, because a reopened pane is a new
 * block; in memory only, so it never outlives the page (a reload has the session memo above).
 * A pane that was following leaves nothing: the default is the bottom.
 */
const left = new Map<string, ScrollMemo>();
/** The most agents remembered at once: the oldest goes first. */
const LEFT_MAX = 100;

/** What a pane's memo is kept under: its agent, else the block (a pane with no agent id in its meta). */
function leftKey(blockId: string): string {
    let agent: unknown;
    try {
        agent = getBlockMetaKeyAtom(blockId, "agentId")();
    } catch {
        // no store (a test); the block id will do
    }
    return typeof agent === "string" && agent !== "" ? `agent:${agent}` : `block:${blockId}`;
}

function rememberLeft(key: string, memo: ScrollMemo | null): void {
    left.delete(key); // a re-set key moves to the end: the oldest is the first
    if (!memo || "bottom" in memo) return;
    left.set(key, memo);
    if (left.size > LEFT_MAX) left.delete(left.keys().next().value as string);
}

/** The position the last pane of this pane's agent left, once; then forgotten. */
function takeLeft(blockId: string): ScrollMemo | undefined {
    const key = leftKey(blockId);
    const memo = left.get(key);
    left.delete(key);
    return memo;
}

/** The pane was asked to open somewhere else: where it was scrolled is not to be put back. */
export function forgetScrollMemo(blockId: string): void {
    left.delete(leftKey(blockId));
    writeSession(KEY + blockId, undefined);
}

/** For tests: forget every remembered position. */
export function resetLeftScrollMemosForTests(): void {
    left.clear();
}

/** Panes that loaded history older than their restore read, this page. */
const olderLoaded = new Set<string>();

/** `useHistoryPagination` loaded an older page into `blockId`'s pane. */
export function noteOlderHistoryLoaded(blockId: string): void {
    olderLoaded.add(blockId);
}

/** How long, and for how many frames at most, a restored position is held while the rows settle. */
const RESTORE_HOLD_MS = 1000;
const RESTORE_HOLD_FRAMES = 60;
/** And for how many at least: a window in the background draws about one a second, and the rows are measured from frame to frame. */
const RESTORE_HOLD_MIN_FRAMES = 5;

/** Record every mounted pane's position now. */
export function saveScrollMemos(): void {
    for (const [blockId, capture] of capturers) writeSession(KEY + blockId, capture() ?? undefined);
}

if (typeof window !== "undefined") window.addEventListener("pagehide", saveScrollMemos);

registerReloadSaver(() => {
    saveScrollMemos();
    return null;
});

/**
 * Whether `blockId` has a saved position that isn't "at the bottom": a row to
 * go back to, which a first screen of the transcript may not hold yet. Doesn't
 * consume the memo (`takeScrollMemo` does, once the history has loaded).
 */
export function hasScrolledUpMemo(blockId: string): boolean {
    if (left.has(leftKey(blockId))) return true;
    const memo = readSession<ScrollMemo>(KEY + blockId);
    return !!memo && typeof memo === "object" && !("bottom" in memo) && typeof memo.nodeId === "string";
}

/** The position `blockId` had when the page went away, once; then forgotten. */
export function takeScrollMemo(blockId: string): ScrollMemo | undefined {
    const memo = readSession<ScrollMemo>(KEY + blockId);
    writeSession(KEY + blockId, undefined);
    if (!memo || typeof memo !== "object") return undefined;
    if ("bottom" in memo) return { bottom: true };
    return typeof memo.nodeId === "string" && typeof memo.offsetPx === "number" ? memo : undefined;
}

/**
 * The pane's position, read from the DOM (a one-time read, when the page goes
 * away): the first row that starts on screen, and how far below the top it
 * starts (a negative offset). Anchoring on the row cut by the top edge instead
 * broke when that row came back a different height (a tall tool output, in the
 * lab: 1411 px into it landed in a later row); a row that starts on screen is
 * placed by its start, whatever its height. Only when one row covers the whole
 * screen is that row used, with the offset into it. Stored unzoomed, like
 * `scrollTop`: `getBoundingClientRect` is in zoomed px under the pane's CSS
 * zoom, so it is divided by `zoom`.
 */
export function captureScrollMemo(scroller: HTMLElement | undefined, following: boolean, zoom = 1): ScrollMemo | null {
    if (following) return { bottom: true };
    if (!scroller) return null;
    const view = scroller.getBoundingClientRect();
    const scale = zoom > 0 ? zoom : 1;
    let cut: { nodeId: string; offsetPx: number } | null = null;
    for (const row of scroller.querySelectorAll<HTMLElement>("[data-node-id]")) {
        const box = row.getBoundingClientRect();
        const nodeId = row.dataset.nodeId;
        if (!nodeId || box.bottom <= view.top + 1) continue;
        if (box.top >= view.top - 1) {
            // Starts on screen (below the top edge, above the bottom one).
            if (box.top < view.bottom) return { nodeId, offsetPx: (view.top - box.top) / scale };
            break;
        }
        cut ??= { nodeId, offsetPx: (view.top - box.top) / scale };
    }
    return cut;
}

/**
 * Record this pane's position when the page goes away, and put it back once
 * its history has loaded (`scrollToRow`: the list's scrollToNode with an
 * offset, which also stops following). Call in the list's setup.
 */
export function useScrollMemo(opts: {
    blockId: string | undefined;
    scroller: () => HTMLElement | undefined;
    following: Accessor<boolean>;
    /** The pane's CSS zoom (1 without one). */
    zoom?: Accessor<number>;
    historyReady: Accessor<boolean>;
    scrollToRow: (nodeId: string, offsetPx: number) => void;
    /** Counts the jumps to a row made in the list; without it there are none. */
    jumps?: () => number;
}): void {
    const { blockId } = opts;
    if (!blockId) return;
    // Set once the pane has taken a place it was given (below). A pane that goes away before its history
    // loaded has not: what it would record is only its default, and would wipe the place still waiting.
    let restored = false;
    const capture = (): ScrollMemo | null =>
        // A place the pane has not gone back to yet (its history is loading, or it is behind another tab) stays the one to keep.
        (restored ? undefined : (left.get(leftKey(blockId)) ?? readSession<ScrollMemo>(KEY + blockId))) ??
        captureScrollMemo(opts.scroller(), untrack(opts.following), opts.zoom ? untrack(opts.zoom) : 1);
    capturers.set(blockId, capture);
    // What the cleanup below reads, kept as plain values: `following` and `zoom` are memos of the pane's state, and
    // reading a stale memo while the pane is being disposed re-runs a computation that is half cleaned. Solid then
    // cleans a node that is already inside its own cleanup and throws (`Cannot read properties of null`), which
    // dropped every effect queued in the same update (a floating window left open when its pane was docked back).
    const last = { following: untrack(opts.following), zoom: opts.zoom ? untrack(opts.zoom) : 1 };
    createEffect(() => {
        last.following = opts.following();
        last.zoom = opts.zoom ? opts.zoom() : 1;
    });
    // The key is read while the pane is mounted: a deleted block's meta is gone by the time the pane's
    // cleanup runs, which would file the place under the block id and lose it for the reopened pane.
    let key = leftKey(blockId);
    createEffect(() => {
        const k = leftKey(blockId);
        if (k.startsWith("agent:")) key = k;
    });
    onCleanup(() => {
        if (capturers.get(blockId) === capture) capturers.delete(blockId);
        // The pane is going away (unmounted behind another tab, or closed): keep where it was scrolled to.
        // The scroller is still attached while the owner is disposed; if it is not, there is nothing to read.
        if (restored) rememberLeft(key, captureScrollMemo(opts.scroller(), last.following, last.zoom));
    });
    // A reload reads only the tail, so a pane scrolled up into pages it loaded
    // later would come back at the bottom.
    // Kept for an hour of the window being used; after that the pane comes back at the bottom, as a reload leaves it.
    const unregister = registerRecycleBlocker(
        () => (olderLoaded.has(blockId) && !untrack(opts.following) ? "an agent pane is scrolled up into older history" : null),
        { idleLimitMs: PLACE_IDLE_LIMIT_MS }
    );
    onCleanup(() => {
        unregister();
        olderLoaded.delete(blockId);
    });
    createEffect(() => {
        if (restored || !opts.historyReady()) return;
        restored = true;
        const fromLeft = takeLeft(blockId);
        const fromSession = takeScrollMemo(blockId); // taken either way: it is used once
        const memo = fromLeft ?? fromSession;
        if (!memo || "bottom" in memo) return; // the default: following, at the bottom
        // After the restored rows' first layout, so the row has a position; then
        // on each frame for a while: the rows above it are measured over the next
        // frames, and a pane that no longer follows keeps nothing in place, so the
        // row drifted (458 px in the lab). Input in the pane ends it at once, and so does
        // going elsewhere from outside the list: a jump (Up, a search) or the bottom (typing).
        const scroller = opts.scroller();
        let userMoved = false;
        const stop = (): void => {
            userMoved = true;
        };
        const types = ["wheel", "pointerdown", "keydown", "touchstart"] as const;
        for (const t of types) scroller?.addEventListener(t, stop, { passive: true, once: true });
        const until = performance.now() + RESTORE_HOLD_MS;
        let frames = 0;
        let jumps = 0;
        let away = false; // the row was gone to, which ends following
        const hold = (): void => {
            if (frames > 0 && (opts.jumps?.() ?? 0) !== jumps) userMoved = true;
            if (away && untrack(opts.following)) userMoved = true;
            if (userMoved) return;
            opts.scrollToRow(memo.nodeId, memo.offsetPx);
            jumps = opts.jumps?.() ?? 0;
            away = !untrack(opts.following);
            if (++frames < RESTORE_HOLD_MIN_FRAMES || (frames < RESTORE_HOLD_FRAMES && performance.now() < until)) requestAnimationFrame(hold);
            else for (const t of types) scroller?.removeEventListener(t, stop);
        };
        requestAnimationFrame(hold);
    });
}
