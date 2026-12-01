// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Auto-discovery pane-overlay clipping. See
// docs/specs/SPEC_PANE_OVERLAY_AUTO_CLIP_2026_05_11.md.
//
// Strategy: any DOM element that paints over a CEF browser pane HWND
// tags itself with `data-pane-overlay`. A MutationObserver watches
// the document for tagged elements appearing / disappearing; each
// tagged element gets its own ResizeObserver so its rect re-measures
// when its content changes. Window resize + scroll trigger a sweep.
// All discovered rects flow into `pane-overlay.ts`'s shared map and
// dispatch via the existing `browser_panes_set_overlay_clip` IPC.
//
// Why an attribute, not a hook: discoverable via grep, hard to
// forget, one observer + one map for all overlays. Future overlays
// can't accidentally regress the airspace bug; tag the root div.

import {
    __deleteAutoOverlayRect,
    __rectFromElement,
    __setAutoOverlayRect,
    __setAutoOverlaySweep,
    isInHiddenPaneTab,
    startHiddenTabWatcher,
} from "./pane-overlay";

const SELECTOR = "[data-pane-overlay]";

const tracked = new WeakSet<Element>();
const observers = new WeakMap<Element, ResizeObserver>();
const styleObservers = new WeakMap<Element, MutationObserver>();
const transitionListeners = new WeakMap<Element, () => void>();
const trackedList = new Set<Element>();

let started = false;
let sweepScheduled = false;

function sweep(): void {
    for (const el of trackedList) {
        if (!document.body.contains(el)) {
            untrack(el);
            continue;
        }
        updateRect(el);
    }
}

/**
 * Whether a scroll of `target` can have moved one of the tracked overlays: the page itself scrolled, or the scroller holds
 * an overlay. A transcript or a tool log scrolling moves nothing that is tagged outside it, and the sweep is a style and
 * layout read per overlay, forced on every frame of a wheel (it was the largest forced-layout block in the scroll runs).
 */
export function scrollMovesOverlay(target: EventTarget | null, overlays: Iterable<Element>): boolean {
    if (!(target instanceof Node) || target === document || target === document.documentElement || target === document.body) return true;
    for (const el of overlays) if (target.contains(el)) return true;
    return false;
}

function onScroll(e: Event): void {
    if (trackedList.size === 0 || !scrollMovesOverlay(e.target, trackedList)) return;
    scheduleSweep();
}

function scheduleSweep(): void {
    if (sweepScheduled) return;
    sweepScheduled = true;
    requestAnimationFrame(() => {
        sweepScheduled = false;
        sweep();
    });
}

/**
 * True when the element is currently visible enough to clip the
 * browser pane underneath: not hidden itself, and not inside a hidden
 * window tab or dormant pane-stack member (which keep their real rects).
 * Exported for unit-testing the visibility filter independently of the
 * DOM observers.
 */
export function isOverlayElementVisible(el: HTMLElement): boolean {
    const cs = window.getComputedStyle(el);
    return !(
        cs.visibility === "hidden" ||
        cs.display === "none" ||
        parseFloat(cs.opacity) === 0 ||
        isInHiddenPaneTab(el)
    );
}

function updateRect(el: Element): void {
    if (!(el instanceof HTMLElement)) return;
    if (!isOverlayElementVisible(el)) {
        __deleteAutoOverlayRect(el);
        return;
    }
    __setAutoOverlayRect(el, __rectFromElement(el));
}

function track(el: Element): void {
    if (tracked.has(el)) {
        updateRect(el);
        return;
    }
    tracked.add(el);
    trackedList.add(el);
    const ro = new ResizeObserver(() => updateRect(el));
    ro.observe(el);
    observers.set(el, ro);
    const so = new MutationObserver(() => updateRect(el));
    // Watch only `style` — class mutations don't change box geometry
    // (the ResizeObserver covers that case), and Solid's classList
    // toggles + portal data-attrs were firing updateRect on every
    // hover-driven `.active` flip for no benefit. See discussion #1097,
    // fix #3.
    so.observe(el, { attributes: true, attributeFilter: ["style"] });
    styleObservers.set(el, so);
    const onTransitionEnd = () => updateRect(el);
    el.addEventListener("transitionend", onTransitionEnd);
    transitionListeners.set(el, onTransitionEnd);
    updateRect(el);
}

function untrack(el: Element): void {
    if (!tracked.has(el)) return;
    tracked.delete(el);
    trackedList.delete(el);
    observers.get(el)?.disconnect();
    observers.delete(el);
    styleObservers.get(el)?.disconnect();
    styleObservers.delete(el);
    const tl = transitionListeners.get(el);
    if (tl) {
        el.removeEventListener("transitionend", tl);
        transitionListeners.delete(el);
    }
    __deleteAutoOverlayRect(el);
}

function trackSubtree(root: Element): void {
    if (root.matches(SELECTOR)) track(root);
    for (const el of root.querySelectorAll(SELECTOR)) track(el);
}

function untrackSubtree(root: Element): void {
    if (tracked.has(root)) untrack(root);
    for (const el of root.querySelectorAll(SELECTOR)) untrack(el);
}

/**
 * Start the auto-clip service. Call once at app startup after the
 * DOM is ready. Idempotent — subsequent calls are no-ops.
 */
export function startPaneOverlayAutoService(): void {
    if (started) return;
    if (typeof navigator !== "undefined" && !navigator.userAgent.includes("Windows")) {
        return;
    }
    started = true;

    const mo = new MutationObserver((muts) => {
        for (const m of muts) {
            if (m.type === "attributes" && m.target instanceof Element) {
                if (m.target.hasAttribute("data-pane-overlay")) {
                    track(m.target);
                } else {
                    untrack(m.target);
                }
                continue;
            }
            for (const node of m.addedNodes) {
                if (node instanceof Element) trackSubtree(node);
            }
            for (const node of m.removedNodes) {
                if (node instanceof Element) untrackSubtree(node);
            }
        }
    });
    mo.observe(document.body, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ["data-pane-overlay"],
    });

    for (const el of document.querySelectorAll(SELECTOR)) track(el);

    // A tab hidden or shown moves no tracked element, so re-measure them all
    // when the hidden-tab markers change (pane-overlay.ts).
    __setAutoOverlaySweep(sweep);
    startHiddenTabWatcher();
    window.addEventListener("resize", scheduleSweep, { passive: true });
    window.addEventListener("scroll", onScroll, { passive: true, capture: true });
}
