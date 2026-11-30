// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Narrow chrome that sheds its lowest-priority parts instead of clipping its last one: a pane header
 * keeps Close reachable, the status bar stays one line.
 *
 * The element is stepped through `tiers`, each a value of its `data-fit` attribute, from nothing
 * (everything shown) to the last (the most hidden), and stops at the first whose content fits its
 * width. The stylesheet says what each tier hides. Fitting is judged from the element's own box and
 * its children's, all in the same units at any chrome zoom, so no pixel threshold depends on the
 * zoom or on how many controls a view adds. An evaluation starts from the full set, so a bar that
 * grows again gets its parts back.
 *
 * Cost. Setting a tier and then measuring makes the browser lay the page out, so the elements of a
 * window are fitted together (`fitAll`): every element's tier is written, then every element is
 * measured, one layout a step however many there are. While a window is resized, an element that
 * is still narrower than its tier below needed is not put back to the full set first: it is only
 * measured, which costs no layout, and is fitted from the full set once the resizing has stopped.
 *
 * A latched element (the status bar) never goes back to fewer tiers because its content changed: a value whose text
 * is a character longer or shorter, right where the content just fits, would otherwise flip it between two tiers
 * for as long as the value keeps changing. It goes up when its content needs it, and comes down only when its width
 * changes (a resize, a chrome zoom step) or `fitToWidth` is called for it. The agent pane's composer strip has the
 * same rule (view/agent/components/composer-row-latch.ts).
 */

import { createEffect, onCleanup, onMount } from "solid-js";
import { useWindowTabDisplayed } from "@/app/workspace/window-tab-visibility";

/** Sub-pixel rounding at a fractional zoom is not an overflow. */
const SLACK_PX = 1;

/** How long after the last size change an element that was only measured is fitted from the full set. */
const SETTLE_MS = 200;

/** One fitted element and what its last fitting found. */
interface Fit {
    el: HTMLElement;
    tiers: readonly string[];
    /** How many more px the element needs than its own content shows (see `Overrun`), or 0. */
    overrun: Overrun | undefined;
    /** The tier it was left at: 0 is none, n is `tiers[n - 1]`. */
    at: number;
    /** The width its content needed at the tier below `at`, where it did not fit. */
    neededBelow: number | undefined;
    /** Whether a change in what the element holds can only raise its tier (see the top of the file). */
    latch: boolean;
    /** The width its observer last reported, so a change of height alone (a row added) is not taken for a resize. */
    lastWidth: number | undefined;
}

const fits = new WeakMap<HTMLElement, Fit>();

/**
 * How many px wider the element must be for a part of it that its own overflow does not show to be visible: a part
 * a child clips without growing the element (the pane header's tab strip, which shrinks and clips the selected tab's
 * buttons rather than overflow). 0 when nothing is cut off; read after each tier is written, so it sees that tier's layout.
 */
export type Overrun = (el: HTMLElement) => number;

function fitOf(el: HTMLElement, tiers: readonly string[], overrun?: Overrun, latch = false): Fit {
    let fit = fits.get(el);
    if (!fit || fit.tiers !== tiers || fit.overrun !== overrun || fit.latch !== latch) {
        fit = { el, tiers, overrun, at: 0, neededBelow: undefined, latch, lastWidth: undefined };
        fits.set(el, fit);
    }
    return fit;
}

const tierName = (fit: Fit, at: number): string | null => (at === 0 ? null : fit.tiers[at - 1]);

/**
 * The width the element's content needs. `scrollWidth` sees only the right side; a row that is
 * pushed to the right edge (`justify-content: flex-end`) overruns on the left, so its children are
 * compared with the element's left edge too. (A `display: contents` child has no box.)
 */
function contentWidth(fit: Fit): number {
    const el = fit.el;
    const clipped = Math.max(0, fit.overrun?.(el) ?? 0);
    if (el.scrollWidth - el.clientWidth > SLACK_PX) return Math.max(el.scrollWidth, el.clientWidth + clipped);
    const left = el.getBoundingClientRect().left;
    let overrun = 0;
    for (const child of el.children) {
        const box = child.getBoundingClientRect();
        if (box.width > 0) overrun = Math.max(overrun, left - box.left);
    }
    return el.clientWidth + Math.max(overrun, clipped);
}

/** Whether a fitting may start at the element's own tier: the tier below still needs more than it has. */
function stillTooNarrow(fit: Fit): boolean {
    if (fit.at === 0 || fit.neededBelow === undefined) return false;
    if (fit.el.getAttribute("data-fit") !== tierName(fit, fit.at)) return false;
    return fit.neededBelow - fit.el.clientWidth > SLACK_PX;
}

/**
 * Where a fitting starts: `full` from the full set (a part changed, a zoom step); `resize` at the element's own tier
 * while it is still too narrow for the one below (the element's width is moving); `keep` at its own tier whatever the
 * tier below needs (what a latched element holds changed).
 */
type Start = "full" | "resize" | "keep";
const RANK: Record<Start, number> = { keep: 0, resize: 1, full: 2 };
const stronger = (a: Start | undefined, b: Start): Start => (a !== undefined && RANK[a] >= RANK[b] ? a : b);

/** Elements measured without being put back to the full set, to be fitted from it once sizes stop changing. */
const unsettled = new Set<Fit>();
let settleTimer: ReturnType<typeof setTimeout> | undefined;

function settleSoon(): void {
    if (settleTimer !== undefined) clearTimeout(settleTimer);
    settleTimer = setTimeout(() => {
        settleTimer = undefined;
        const waiting = [...unsettled].filter((fit) => fit.el.isConnected);
        unsettled.clear();
        fitAll(new Map<Fit, Start>(waiting.map((fit) => [fit, "full"])));
    }, SETTLE_MS);
}

/**
 * Fits every element of `work`, a step at a time: each element's tier for the step is written, then
 * each is measured, so a step costs one layout. `Start` says where each element begins.
 */
function fitAll(work: Map<Fit, Start>): void {
    let open: { fit: Fit; at: number }[] = [];
    for (const [fit, start] of work) {
        const stay = start === "keep" ? fit.at > 0 : start === "resize" && stillTooNarrow(fit);
        // A fitting that keeps its tier because the width is moving is finished from the full set when it stops; one
        // that keeps it because a value changed leaves a pending finish as it was.
        if (start !== "keep") {
            if (stay) unsettled.add(fit);
            else unsettled.delete(fit);
        }
        open.push({ fit, at: stay ? fit.at : 0 });
    }
    if (unsettled.size > 0) settleSoon();
    while (open.length > 0) {
        for (const { fit, at } of open) {
            const tier = tierName(fit, at);
            if (fit.el.getAttribute("data-fit") === tier) continue;
            if (tier === null) fit.el.removeAttribute("data-fit");
            else fit.el.setAttribute("data-fit", tier);
        }
        const next: typeof open = [];
        for (const step of open) {
            const { fit, at } = step;
            const needed = contentWidth(fit);
            if (needed - fit.el.clientWidth > SLACK_PX && at < fit.tiers.length) {
                fit.neededBelow = needed;
                next.push({ fit, at: at + 1 });
                continue;
            }
            fit.at = at;
            if (at === 0) fit.neededBelow = undefined;
        }
        open = next;
    }
}

/** Sets `el`'s `data-fit` to the first of `tiers` at which it no longer overflows (the last one if none does). */
export function fitToWidth(el: HTMLElement, tiers: readonly string[], overrun?: Overrun, latch = false): void {
    fitAll(new Map<Fit, Start>([[fitOf(el, tiers, overrun, latch), "full"]]));
}

/** What the window's observer watches: a fitted element itself, or a part whose size says its content changed. */
const observed = new Map<Element, { fit: Fit; part: boolean }>();
let observer: ResizeObserver | undefined;

/** What the observer says of one target, and whether it moves its latched element's width (a height change alone does not). */
interface SizeEntry {
    target: Element;
    contentRect?: { width: number };
}

function startFor(entry: SizeEntry, watched: { fit: Fit; part: boolean }): Start | undefined {
    const { fit, part } = watched;
    if (part) return fit.latch ? "keep" : "full";
    const width = entry.contentRect?.width;
    if (fit.latch && width !== undefined) {
        const same = fit.lastWidth !== undefined && Math.abs(width - fit.lastWidth) < SLACK_PX / 2;
        fit.lastWidth = width;
        if (same) return undefined;
    }
    return "resize";
}

/** One callback for every fitted element whose size changed in a frame, so they are fitted together. */
function onSizes(entries: readonly SizeEntry[]): void {
    const work = new Map<Fit, Start>();
    for (const entry of entries) {
        const watched = observed.get(entry.target);
        const start = watched && startFor(entry, watched);
        if (watched && start) work.set(watched.fit, stronger(work.get(watched.fit), start));
    }
    fitAll(work);
}

function observe(target: Element, fit: Fit, part: boolean): void {
    observer ??= new ResizeObserver(onSizes);
    observed.set(target, { fit, part });
    observer.observe(target);
}

function unobserve(target: Element): void {
    observed.delete(target);
    observer?.unobserve(target);
    if (observed.size === 0) {
        observer?.disconnect();
        observer = undefined;
    }
}

/** Elements whose trigger changed, to be fitted together by the next frame. */
const dueAtFrame = new Set<Fit>();
let dueFrame: number | undefined;

/**
 * The elements of a window whose trigger changes together (every pane header and the status bar, at a chrome zoom
 * step) are fitted by ONE frame callback: a callback each would write a tier and measure it one element at a time,
 * a layout of the whole window per element and per tier, where `fitAll` costs one layout a step.
 */
function fitAtNextFrame(fit: Fit): void {
    dueAtFrame.add(fit);
    if (dueFrame !== undefined) return;
    dueFrame = -1; // set before the call: a frame that runs at once must find it set
    const id = requestAnimationFrame(() => {
        dueFrame = undefined;
        const work = new Map<Fit, Start>();
        for (const due of dueAtFrame) work.set(due, "full");
        dueAtFrame.clear();
        fitAll(work);
    });
    if (dueFrame === -1) dueFrame = id;
}

function unfitAtNextFrame(fit: Fit): void {
    dueAtFrame.delete(fit);
    if (dueAtFrame.size === 0 && dueFrame !== undefined) {
        if (dueFrame !== -1) cancelAnimationFrame(dueFrame);
        dueFrame = undefined;
    }
}

/**
 * Fits the element `getEl` returns once mounted, again when it or any of `watch(el)` changes size
 * (the parts whose own width follows what a view puts in them), and after `trigger()` changes (a
 * chrome zoom change resizes nothing the observer sees).
 */
export function useWidthFit(
    getEl: () => HTMLElement | undefined,
    tiers: readonly string[],
    watch: (el: HTMLElement) => Element[] = () => [],
    trigger?: () => unknown,
    overrun?: Overrun,
    latch = false,
): void {
    // A window tab that is not shown skips layout while the chrome zoom steps (workspace.tsx), and measuring it
    // would make the browser lay it out: it is fitted when the tab is shown.
    const displayed = useWindowTabDisplayed();
    onMount(() => {
        const el = getEl();
        if (!el) return;
        const fit = fitOf(el, tiers, overrun, latch);
        if (typeof ResizeObserver !== "undefined") {
            const parts = watch(el);
            observe(el, fit, false);
            for (const part of parts) observe(part, fit, true);
            onCleanup(() => {
                unsettled.delete(fit);
                for (const target of [el, ...parts]) unobserve(target);
            });
        }
        if (!trigger) return;
        createEffect(() => {
            trigger();
            if (!displayed()) return;
            // The new zoom is written to the page after the signal changes: measure once it is. Every element
            // whose trigger changed in this frame is fitted by the one frame callback, together (`fitAll`).
            fitAtNextFrame(fit);
            onCleanup(() => unfitAtNextFrame(fit));
        });
    });
}
