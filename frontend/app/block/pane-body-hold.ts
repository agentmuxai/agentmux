// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane's body holds the size it had when a splitter drag began, and the pane's frame, header and the border
 * follow the pointer. While a border is dragged, each pointer move used to lay out every pane at its new size: a
 * terminal refitted its grid, an agent pane reflowed its rows, an editor relaid out, all of it on every frame, and
 * the drag felt slow. Held, the body keeps its size and is clipped by the frame (the frame's own background shows
 * in what a growing pane gains), so none of that happens during the drag; on release the hold is dropped and each
 * body lays out once at the final size, which is when a terminal refits and the pty hears of it.
 *
 * Which panes: the panes the drag resizes (with Shift, every sibling; a pane the drag does not resize is not held).
 * Not a browser pane: its page is a native window that follows the pane's rect, so a held body would leave it at the
 * old size over its neighbour (it settles as it did).
 *
 * How fresh a held body is: a body is held so that a pointer move does not cost it a layout, not so that it is stale.
 * A body whose catch-up costs the next frame no more than a frame (CHEAP_FRAME_MS) follows its frame on every frame,
 * as a window resize does, several to a frame while that stays free (a tab of many light panes is not a ring of frames);
 * the rest wait for the pace or a pause. A body that costs the next frame more than that but less than HEAVY_FRAME_MS (a
 * code editor, about 32 ms) is medium: it catches up every MEDIUM_PACE_MS, one such body a pace, so it follows the border
 * a few times a second at one late frame each. The reasoning, the measurements and the history are
 * in docs/specs/SPEC_PANE_RESIZE_LIVE_CONTENT_2026_12_04.md; the transcript, the one body that stays heavy, is task 48765.
 */

import { createEffect, createSignal, onCleanup, untrack, type Accessor } from "solid-js";
import { MIN_MOVES, PERF_LOG_PREFIX, summarizeLags } from "@/app/element/ui/drag-lag";

/** The size, in CSS px, of the box a pane's view is laid out in: its content box. */
export interface BodyHold {
    width: number;
    height: number;
}

/** Views whose body is never held: a native window follows the pane's rect. */
const NEVER_HELD_VIEWS: ReadonlySet<string> = new Set(["browser"]);

/**
 * Views whose body is taken to cost a layout a frame cannot spare (a long transcript re-measures its rows), whatever it
 * holds: heavy from the start. This is by kind, so an empty agent picker is held as a transcript is; measuring it is
 * the second step of the spec above.
 */
const HEAVY_VIEWS: ReadonlySet<string> = new Set(["agent"]);

/** Whether a pane showing `view` holds its body during a splitter drag. */
export function holdsBodyDuringDrag(view: string | undefined): boolean {
    return !(view !== undefined && NEVER_HELD_VIEWS.has(view));
}

/**
 * The content box of `content` (`.block-content`), the size its view has now: its inner size less its padding.
 * Null when it has none (not laid out, hidden).
 */
export function measureBodyHold(content: HTMLElement): BodyHold | null {
    const style = getComputedStyle(content);
    const px = (v: string) => Number.parseFloat(v) || 0;
    const width = content.clientWidth - px(style.paddingLeft) - px(style.paddingRight);
    const height = content.clientHeight - px(style.paddingTop) - px(style.paddingBottom);
    return width > 0 && height > 0 ? { width, height } : null;
}

/**
 * How long, during a drag, a held body may go without being laid out again at the size its frame has by then, in
 * ms. The body is never laid out per pointer move (that was the slowness): the bodies catch up when the pointer
 * pauses (DRAG_PAUSE_MS), and at the latest this long after the last catch-up while it keeps moving, one pane to
 * a frame and not when the page is behind (see below), so a terminal or a transcript is not left broken until
 * release. `localStorage["agentmux:pane-drag-refresh-ms"]` overrides it for tuning (0: only on release).
 */
export const DEFAULT_DRAG_REFRESH_MS = 500;
const REFRESH_KEY = "agentmux:pane-drag-refresh-ms";

/** A pointer that has not moved for this long, in ms, is a pause: the bodies catch up. */
export const DRAG_PAUSE_MS = 80;
/** A frame that began this long, in ms, after the one before it means the page is behind: no body catches up in it. */
export const BEHIND_FRAME_MS = 28;
/** Unless the bodies have waited this many paces: a page that is always behind is not left held until release. */
export const STARVED_ROUNDS = 3;
/**
 * A body whose catch-up was followed by a frame that began this long or less after it, in ms, cost the page about
 * nothing (a frame is 16.7 ms at 60 Hz): it is cheap, and catches up on every frame its size has changed, as a window
 * resize lays it out. It sits under BEHIND_FRAME_MS so that the margin between "cheap" and "made the page late" is a
 * frame's jitter.
 */
export const CHEAP_FRAME_MS = 24;
/**
 * A body whose catch-up cost the next frame more than CHEAP_FRAME_MS but no more than this, in ms, is medium (a code
 * editor relaying out, about 32 ms): it makes one late frame, not a stall. Over this it is heavy. The bounds are a frame
 * and a half to three frames of the page; the measured editor (frame-after p50 32 ms) sits inside them.
 */
export const HEAVY_FRAME_MS = 50;
/**
 * A medium body catches up on its own short pace, in ms, while the pointer moves: one medium body per pace, whatever
 * their number, so the late frames it makes are at most one in about nine. Not the 500 ms of a body that has not been
 * measured, and not a pause as the heavy ones wait for.
 */
export const MEDIUM_PACE_MS = 150;

export function dragRefreshMs(): number {
    try {
        const stored = Number(globalThis.localStorage?.getItem(REFRESH_KEY));
        if (stored >= 0 && Number.isFinite(stored) && globalThis.localStorage?.getItem(REFRESH_KEY) !== null) return stored;
    } catch {
        // No storage: the usual pace.
    }
    return DEFAULT_DRAG_REFRESH_MS;
}

// A round of catching up bumps this once it has been through every held pane: a held thing that is not a body (a
// browser pane's native page) catches up on it.
const [holdTick, setHoldTick] = createSignal(0);
/** The drag's catch-up clock, for a held thing that is not a body (a browser pane's native page): it catches up on each round. */
export const dragRefreshTick: Accessor<number> = holdTick;

/** Lays one held body out again at its frame's size; false when it had nothing to do (its size has not changed). */
type CatchUp = () => boolean;

/**
 * The window's one catch-up clock for every held pane of a drag. A pane that lays its body out again costs a layout
 * (a terminal refits, a transcript re-measures its rows): all of them in one go made a frame of 100 ms and more, which
 * is where the border stalled behind the pointer. So a round goes through the panes one body to a frame, never in a frame
 * that began late (the page is behind), and only when the pointer has paused or the bodies have waited the pace.
 */
const catchUps = new Set<CatchUp>();
let clockFrame: number | undefined;
let lastMoveAt = 0;
let lastFrameAt = 0;
let lastRoundAt = 0;
let round: CatchUp[] | null = null;
// A body whose catch-up was followed by a frame that began late is heavy: it waits for a pause (or the release), never
// for the pace, because its layout (33 to 117 ms for a long transcript, measured in task 48765) is a late frame for the
// border each time.
const heavy = new WeakSet<CatchUp>();
// A body whose catch-up cost the frame after it no more than a frame (CHEAP_FRAME_MS) is cheap: it follows its frame on
// every frame, not on the pace. A body that has not caught up yet in this drag is tried once, and the cost says which.
const cheap = new WeakSet<CatchUp>();
// A body whose catch-up cost the frame after it more than a frame but less than HEAVY_FRAME_MS is medium: it catches up
// on MEDIUM_PACE_MS, a body at a time, not on the pace and not only at a pause.
const medium = new WeakSet<CatchUp>();
const lastRunAt = new WeakMap<CatchUp, number>();
let lastMediumAt = 0;
const tried = new WeakSet<CatchUp>();
let fastRound = false;
// The bodies a quick round lays out in one frame: they share it while that costs the next frame no more than a frame, the
// way TCP shares a link (up one after a good frame, halved after a late one). A frame with a single body is as before.
const MAX_SHARED = 6;
let quickBudget = 1;
// After a late shared frame the budget stays down until this time: the group is served in smaller ones (alone, at one)
// for a pace first, so that the next growth is not made at once on the strength of one quiet frame.
let growAfter = 0;
let lastRan: { runs: CatchUp[]; at: number } | null = null;


/**
 * How far behind its frame a held body was, per drag, as one `[perf] border-content` line next to the border's own
 * (`[perf] border-drag`, element/ui/drag-lag.ts): the border's lag says the drag was smooth, this says how fresh the
 * content was while it was. A body is behind from the first frame its frame changed size after its last catch-up (the
 * size observer's report) until it catches up, or the drag ends. Measure only: it changes nothing the clock does.
 */
interface ContentStats {
    moves: number;
    firstMoveAt: number;
    lastMoveAt: number;
    /**
     * Per view kind: the catch-ups that ran mid-drag, how far behind each body was when it caught up (ms), and what
     * each cost the page: the time from the frame it ran in to the next frame (`after`, ms; about one frame when it
     * cost nothing, more when its layout made the next frame late).
     */
    byView: Map<string, { n: number; behind: number[]; after: number[] }>;
    /** Bodies still behind when the drag ended, by how far (ms). */
    atRelease: number[];
    /** The gap between frames that ran no catch-up (ms): what a frame is on this page, to read `after` against. */
    frameGaps: number[];
}
let stats: ContentStats | null = null;
/** When each body's frame first changed size after its last catch-up (the size observer's report). */
const behindSince = new WeakMap<HTMLElement, number>();
/** Each held body's view kind and element, for the numbers above. */
const bodyOf = new Map<CatchUp, { view: string; el: HTMLElement | null | undefined }>();

function noteCaughtUp(view: string, el: HTMLElement): void {
    const since = behindSince.get(el);
    behindSince.delete(el);
    if (!stats || since === undefined) return;
    const v = viewStats(stats, view);
    v.n++;
    v.behind.push(performance.now() - since);
}

function viewStats(s: ContentStats, view: string): { n: number; behind: number[]; after: number[] } {
    const have = s.byView.get(view);
    if (have) return have;
    const made = { n: 0, behind: [] as number[], after: [] as number[] };
    s.byView.set(view, made);
    return made;
}

/** Frame gaps kept for the line: a drag draws a few hundred frames at most, and a long hold must not grow the list. */
const MAX_FRAME_GAPS = 2000;

/** The frame after one that ran `run`'s catch-up began `gap` ms after it, or, with no catch-up in it, after any frame. */
function noteFrameGap(run: CatchUp | undefined, gap: number): void {
    if (!stats) return;
    const body = run && bodyOf.get(run);
    if (body) viewStats(stats, body.view).after.push(gap);
    else if (!run && stats.frameGaps.length < MAX_FRAME_GAPS) stats.frameGaps.push(gap);
}

function logContentStats(s: ContentStats): void {
    if (s.moves < MIN_MOVES) return;
    const views = [...s.byView]
        .filter(([, v]) => v.n > 0 || v.after.length > 0)
        .map(([view, v]) => {
            const b = summarizeLags(v.n, v.behind);
            const cost = summarizeLags(v.after.length, v.after);
            const after = cost.drawn ? `; frame-after p50=${cost.p50}ms worst=${cost.worst}ms` : "";
            return `${view}(n=${v.n} p50=${b.p50}ms worst=${b.worst}ms${after})`;
        });
    const frames = summarizeLags(s.frameGaps.length, s.frameGaps);
    const tail = summarizeLags(s.atRelease.length, s.atRelease);
    console.warn(
        `${PERF_LOG_PREFIX} border-content moves=${s.moves} drag=${Math.round(s.lastMoveAt - s.firstMoveAt)}ms refresh=${dragRefreshMs()}ms ` +
            `mid-drag catch-ups ${views.length ? views.join(" ") : "none"}; behind at release ${tail.drawn}${tail.drawn ? ` worst=${tail.worst}ms` : ""}; ` +
            `frames without one p50=${frames.p50}ms p95=${frames.p95}ms`
    );
}

function onDragPointerMove(e: Event): void {
    lastMoveAt = e.timeStamp;
    if (!stats) return;
    stats.moves++;
    stats.firstMoveAt ||= e.timeStamp;
    stats.lastMoveAt = e.timeStamp;
}

/**
 * The medium bodies' turn: while the pointer moves, one of them, the one that has waited longest, catches up every
 * MEDIUM_PACE_MS. Its frame is the only one in the round (its cost is its own to read), and it is a late frame the border
 * takes once. A pause or a round in progress serves them with the rest.
 */
function runMedium(t: number): boolean {
    if (round || t - lastMoveAt >= DRAG_PAUSE_MS || t - lastMediumAt < MEDIUM_PACE_MS) return false;
    const due = [...catchUps]
        .filter((run) => medium.has(run) && !heavy.has(run))
        .sort((a, b) => (lastRunAt.get(a) ?? 0) - (lastRunAt.get(b) ?? 0));
    for (const run of due) {
        if (!run()) continue;
        lastRan = { runs: [run], at: t };
        lastRunAt.set(run, t);
        lastMediumAt = t;
        return true;
    }
    return false;
}

function clockStep(t: number): void {
    clockFrame = undefined;
    if (catchUps.size === 0) return;
    const behind = lastFrameAt > 0 && t - lastFrameAt > BEHIND_FRAME_MS;
    if (lastRan) {
        // What the catch-up cost: how long the frame after it took to begin.
        const cost = t - lastRan.at;
        const runs = lastRan.runs;
        if (runs.length > 1) {
            // Which of several cost it is unknown: none is blamed, the group is made smaller.
            if (cost > CHEAP_FRAME_MS) {
                quickBudget = Math.max(1, Math.floor(runs.length / 2));
                growAfter = t + dragRefreshMs();
                // A body not known to be cheap is tried again on its own, so that its own cost is what is measured.
                for (const run of runs) if (!cheap.has(run)) tried.delete(run);
            } else {
                for (const run of runs) cheap.add(run);
                if (t >= growAfter && runs.length >= quickBudget) quickBudget = Math.min(MAX_SHARED, quickBudget + 1);
            }
        } else {
            const run = runs[0];
            // A kind that is known to be heavy stays so whatever one catch-up cost.
            const byKind = HEAVY_VIEWS.has(bodyOf.get(run)?.view ?? "");
            if (cost <= CHEAP_FRAME_MS) {
                cheap.add(run);
                medium.delete(run);
                // A body that made one late frame is not heavy for the rest of the drag: a quiet frame after it says so.
                if (heavy.has(run) && !byKind) heavy.delete(run);
                if (quickBudget === 1 && t >= growAfter) quickBudget = 2;
            } else {
                cheap.delete(run);
                if (cost > HEAVY_FRAME_MS) {
                    medium.delete(run);
                    heavy.add(run);
                } else if (!byKind) {
                    medium.add(run);
                    heavy.delete(run);
                }
            }
        }
    }
    if (lastFrameAt > 0) noteFrameGap(lastRan?.runs[0], t - lastFrameAt);
    lastRan = null;
    lastFrameAt = t;
    const pace = dragRefreshMs();
    // A page that is only ever late (a display that draws 30 times a second) still catches up, at a bounded wait.
    const starved = t - lastRoundAt >= pace * STARVED_ROUNDS;
    if ((!behind || starved) && pace > 0 && !runMedium(t)) {
        const paused = t - lastMoveAt >= DRAG_PAUSE_MS;
        if (!round && (paused || t - lastRoundAt >= pace)) {
            // The pace's round is for the bodies the quick rounds do not serve: a cheap body follows its frame already.
            round = [...catchUps].filter((run) => paused || (!heavy.has(run) && !cheap.has(run) && !medium.has(run)));
            fastRound = false;
        }
        if (!round) {
            // Between rounds, the bodies that cost a frame nothing (or are not known to yet) follow their frames.
            const quick = [...catchUps].filter((run) => !heavy.has(run) && (cheap.has(run) || !tried.has(run)));
            if (quick.length > 0) {
                round = quick;
                fastRound = true;
            }
        }
        if (round) {
            // The bodies that have nothing to do cost nothing: the frame is spent on the first that lays out.
            const share = fastRound ? quickBudget : 1;
            const ran: CatchUp[] = [];
            while (round.length > 0 && ran.length < share) {
                // A body whose cost is not known is laid out alone in its frame, so that the cost is its own.
                if (ran.length > 0 && !tried.has(round[0])) break;
                const next = round.shift()!;
                const known = tried.has(next);
                if (catchUps.has(next) && next()) {
                    ran.push(next);
                    tried.add(next);
                    if (!known) break;
                }
            }
            if (ran.length > 0) lastRan = { runs: ran, at: t };
            if (round.length === 0) {
                round = null;
                // A quick round is not the pace's round: the pace's wait and the browser pages' clock are not touched by it.
                if (!fastRound) {
                    lastRoundAt = t;
                    setHoldTick((n) => n + 1);
                }
            }
        }
    }
    clockFrame = requestAnimationFrame(clockStep);
}

function addCatchUp(run: CatchUp, body: { view: string; el: HTMLElement | null | undefined }): void {
    bodyOf.set(run, body);
    if (catchUps.size === 0) {
        stats = { moves: 0, firstMoveAt: 0, lastMoveAt: 0, byView: new Map(), atRelease: [], frameGaps: [] };
        lastFrameAt = 0;
        quickBudget = 1;
        growAfter = 0;
        lastRoundAt = performance.now();
        lastMediumAt = lastRoundAt;
        lastMoveAt = lastRoundAt;
        window.addEventListener("pointermove", onDragPointerMove, { capture: true, passive: true });
        if (typeof requestAnimationFrame === "function" && dragRefreshMs() > 0) clockFrame = requestAnimationFrame(clockStep);
    }
    catchUps.add(run);
}

function removeCatchUp(run: CatchUp): void {
    catchUps.delete(run);
    const body = bodyOf.get(run);
    bodyOf.delete(run);
    // A body that is never held (a browser pane's native page follows its frame) is behind by nothing.
    const since = body?.el && holdsBodyDuringDrag(body.view) ? behindSince.get(body.el) : undefined;
    if (stats && since !== undefined) stats.atRelease.push(performance.now() - since);
    if (catchUps.size > 0) return;
    if (stats) logContentStats(stats);
    stats = null;
    window.removeEventListener("pointermove", onDragPointerMove, { capture: true });
    if (clockFrame !== undefined) cancelAnimationFrame(clockFrame);
    clockFrame = undefined;
    round = null;
}

/** Whether a splitter drag is on in this window: for what only needs to keep up with the page while none is. */
export function splitterDragActive(): boolean {
    return catchUps.size > 0;
}

// A pane's body size is kept up to date by a ResizeObserver, so a drag never has to ask the page for a layout (reading
// clientWidth after the drag's first writes forced one, tens of ms on a crowded window, inside the first pointer move).
// Observers report after layout, every frame the frame's size changes: the last report is the size the body has now.
const observedSizes = new WeakMap<HTMLElement, BodyHold | null>();
let sizeObserver: ResizeObserver | undefined;

function observeBody(el: HTMLElement): void {
    if (typeof ResizeObserver === "undefined") return;
    sizeObserver ??= new ResizeObserver((entries) => {
        for (const e of entries) {
            const el = e.target as HTMLElement;
            if (!behindSince.has(el)) behindSince.set(el, performance.now());
            const box = e.contentBoxSize?.[0];
            const width = box ? box.inlineSize : e.contentRect.width;
            const height = box ? box.blockSize : e.contentRect.height;
            observedSizes.set(e.target as HTMLElement, width > 0 && height > 0 ? { width, height } : null);
        }
    });
    sizeObserver.observe(el);
}

function unobserveBody(el: HTMLElement): void {
    sizeObserver?.unobserve(el);
    observedSizes.delete(el);
}

/** The body size of `el` now: the observer's last report, or a measurement when it has not reported yet. */
function bodySize(el: HTMLElement): BodyHold | null {
    return observedSizes.has(el) ? (observedSizes.get(el) ?? null) : measureBodyHold(el);
}

const sameHold = (a: BodyHold | null, b: BodyHold | null): boolean =>
    a === b || (a !== null && b !== null && Math.abs(a.width - b.width) < 1 && Math.abs(a.height - b.height) < 1);

/** Whether a splitter drag is changing this pane's size now: the layout is dragging, and the pane is one it holds. */
export function paneHeldByDrag(nodeModel: { isSplitterDragging?: Accessor<boolean>; isSplitterHeld?: Accessor<boolean> }): boolean {
    return (nodeModel.isSplitterDragging?.() ?? false) && (nodeModel.isSplitterHeld?.() ?? true);
}

/**
 * The size this pane's body holds, or null: measured when a splitter drag begins, kept while the drag goes on
 * (laid out again at the frame's size every `dragRefreshMs()`, once, when the frame's size has changed), and dropped
 * when the drag ends. `dragging` is true for a pane whose size the drag changes. Declare it before any memo that
 * reads it.
 */
export function usePaneBodyHold(
    dragging: Accessor<boolean>,
    content: () => HTMLElement | null | undefined,
    view: Accessor<string | undefined>,
): Accessor<BodyHold | null> {
    const [hold, setHold] = createSignal<BodyHold | null>(null, { equals: sameHold });
    createEffect(() => {
        if (!dragging()) return setHold(null);
        let begun = false;
        const catchUp: CatchUp = () => {
            const el = content();
            if (!el || !holdsBodyDuringDrag(untrack(view))) return false;
            // The size it holds as the drag begins is no catch-up: nothing is behind yet.
            if (!begun) behindSince.delete(el);
            const next = bodySize(el);
            if (sameHold(untrack(hold), next)) {
                // The frame went back to the size the body holds: it is not behind by anything now.
                if (begun) behindSince.delete(el);
                return false;
            }
            setHold(next);
            if (begun) noteCaughtUp(untrack(view) ?? "?", el);
            return true;
        };
        // The body holds the size it has as the drag begins; later it catches up with the clock.
        catchUp();
        begun = true;
        const kind = untrack(view);
        if (kind !== undefined && HEAVY_VIEWS.has(kind)) heavy.add(catchUp);
        addCatchUp(catchUp, { view: untrack(view) ?? "?", el: content() });
        onCleanup(() => {
            // Released before the clock ran: a frame that went back to the held size is not behind by anything.
            const el = content();
            if (el && behindSince.has(el) && sameHold(untrack(hold), bodySize(el))) behindSince.delete(el);
            removeCatchUp(catchUp);
        });
    });
    createEffect(() => {
        const el = content();
        if (!el) return;
        observeBody(el);
        onCleanup(() => unobserveBody(el));
    });
    return hold;
}

/** The custom properties `.block-content--held` (block.scss) reads. */
export function bodyHoldVars(hold: BodyHold | null): Record<string, string> {
    return hold ? { "--held-width": `${hold.width}px`, "--held-height": `${hold.height}px` } : {};
}
