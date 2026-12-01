// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * createScrollEdges — whether a horizontally scrolling box has content past
 * its left and right edges, for the edge-fade cue (`scroll-edge-fade` in
 * mixins.scss) on strips with a hidden scrollbar: a pane's tab strip, the
 * window's tab strip.
 *
 * Measured on scroll, on a resize of the box or its first child, and when its
 * children change (tabs added, removed, or resized through their inline
 * style), at most once per frame: reading layout in an observer callback
 * forces it on every frame of a window drag. Call during component setup.
 *
 * With `flushItem` (the selected tab), `flushLeft` says whether that item's left
 * edge sits at the box's left edge, or inside the left fade where a strip scrolled
 * to its end cannot bring it further, while content lies beyond it: the strip drops
 * its left fade there, so the item is not dimmed. `fadeless` says the item is too wide
 * to sit between the two fades (a very narrow strip, a high chrome zoom): both fades
 * give way to it, so its close button is not dimmed or cut. `remeasure` asks for a
 * measure when the item changes without a scroll.
 */

import { createSignal, onCleanup, onMount, type Accessor } from "solid-js";
import { MEASURE_FADE, measureTask } from "./measure-scheduler";
import { STRIP_EDGE_FADE_PX } from "./strip-reveal";

/** Whether an item `itemWidth` wide cannot sit between the two fades of a box `clientWidth` wide (both in the box's own px). */
export function fadeGivesWay(clientWidth: number, itemWidth: number, fadePx: number = STRIP_EDGE_FADE_PX): boolean {
    return clientWidth > 0 && itemWidth > 0 && itemWidth > clientWidth - 2 * fadePx;
}

export function createScrollEdges(
    el: () => HTMLElement | undefined,
    flushItem?: () => HTMLElement | undefined
): {
    moreLeft: Accessor<boolean>;
    moreRight: Accessor<boolean>;
    flushLeft: Accessor<boolean>;
    fadeless: Accessor<boolean>;
    remeasure: () => void;
} {
    const [moreLeft, setMoreLeft] = createSignal(false);
    const [moreRight, setMoreRight] = createSignal(false);
    const [flushLeft, setFlushLeft] = createSignal(false);
    const [fadeless, setFadeless] = createSignal(false);
    let remeasure = () => {};
    onMount(() => {
        const box = el();
        if (!box) return;
        const measure = () => {
            setMoreLeft(box.scrollLeft > 1);
            setMoreRight(box.scrollLeft + box.clientWidth < box.scrollWidth - 1);
            const item = flushItem?.();
            let atLeft = false;
            let narrow = false;
            if (item) {
                // Rects are in viewport pixels, scrollLeft and the fade in the box's own: divide by the zoom.
                const boxRect = box.getBoundingClientRect();
                const zoom = box.offsetWidth > 0 ? boxRect.width / box.offsetWidth : 1;
                const itemRect = item.getBoundingClientRect();
                const offset = (itemRect.left - boxRect.left) / zoom;
                atLeft = box.scrollLeft > 1 && offset >= -1.5 && offset < STRIP_EDGE_FADE_PX;
                narrow = fadeGivesWay(box.clientWidth, itemRect.width / zoom);
            }
            setFadeless(narrow);
            setFlushLeft(atLeft);
        };
        // After the tab strip takes its step in the same frame: the fades read the widths it leaves (measure-scheduler.ts).
        const look = measureTask(MEASURE_FADE, measure);
        const schedule = () => look.request();
        remeasure = schedule;
        const ro = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(schedule);
        ro?.observe(box);
        if (box.firstElementChild) ro?.observe(box.firstElementChild);
        const mo = typeof MutationObserver === "undefined" ? undefined : new MutationObserver(schedule);
        mo?.observe(box, { childList: true, subtree: true, attributes: true, attributeFilter: ["style"] });
        box.addEventListener("scroll", schedule, { passive: true });
        measure();
        onCleanup(() => {
            ro?.disconnect();
            mo?.disconnect();
            box.removeEventListener("scroll", schedule);
            look.cancel();
        });
    });
    return { moreLeft, moreRight, flushLeft, fadeless, remeasure: () => remeasure() };
}
