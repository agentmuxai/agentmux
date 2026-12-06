// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A bar that goes onto rows (StatusBar.scss) wraps between its items, so a separator can land at the end of one row
 * or the start of the next, where it separates nothing. This finds those and marks them (`data-row-edge`; the
 * stylesheet does not draw a marked one, and it keeps its width, so marking moves nothing and cannot change the row
 * count). The decision is pure (`separatorsAtRowEdges`); the rest reads the bar's layout once per change.
 */

import { onCleanup, onMount } from "solid-js";
import { ROW_TIERS } from "./status-bar-fit";

/** One thing laid out in the bar's flow: where its row is (its vertical centre), how wide, and whether it is a separator. */
export interface FlowItem {
    centre: number;
    width: number;
    separator: boolean;
}

/** Items of one row share a centre (the flow centres them); a row below is at least a row's height lower. */
const SAME_ROW_PX = 3;

/**
 * Which of `items` (in flow order) are separators that have nothing but separators before them on their row, or
 * nothing after them. An item with no width is not there (a hidden slot).
 */
export function separatorsAtRowEdges(items: readonly FlowItem[]): boolean[] {
    const rows: number[] = [];
    let row = -1;
    let last: number | undefined;
    for (const item of items) {
        if (item.width > 0) {
            if (last === undefined || Math.abs(item.centre - last) > SAME_ROW_PX) row++;
            last = item.centre;
        }
        rows.push(row);
    }
    const readouts = (r: number, from: number, to: number) => {
        for (let i = from; i < to; i++) if (rows[i] === r && items[i].width > 0 && !items[i].separator) return true;
        return false;
    };
    return items.map((item, i) => item.width > 0 && item.separator && !(readouts(rows[i], 0, i) && readouts(rows[i], i + 1, items.length)));
}

/** The things the flow lays out, in order: a `display: contents` element has no box, so its children stand in for it. */
function flowElements(parent: Element, out: HTMLElement[] = []): HTMLElement[] {
    for (const child of parent.children) {
        if (!(child instanceof HTMLElement)) continue;
        if (getComputedStyle(child).display === "contents") flowElements(child, out);
        else out.push(child);
    }
    return out;
}

/** The elements `markRowEdges` reads, so a change in their size (a readout's width steps up) is a change it must see. */
export function flowItemsOf(bar: HTMLElement): HTMLElement[] {
    const flow = bar.querySelector<HTMLElement>(".status-bar-flow");
    return flow ? flowElements(flow).filter((el) => !el.classList.contains("stat-separator")) : [];
}

/** Marks the separators of `bar` that sit at the edge of a row, and unmarks the others (and all of them on one row). */
export function markRowEdges(bar: HTMLElement): void {
    const flow = bar.querySelector<HTMLElement>(".status-bar-flow");
    if (!flow) return;
    const elements = ROW_TIERS.includes(bar.getAttribute("data-fit") ?? "") ? flowElements(flow) : [];
    const items = elements.map((el): FlowItem => {
        const box = el.getBoundingClientRect();
        return { centre: box.top + box.height / 2, width: box.width, separator: el.classList.contains("stat-separator") };
    });
    const edges = separatorsAtRowEdges(items);
    const marked = new Set<Element>();
    elements.forEach((el, i) => {
        if (!edges[i]) return;
        marked.add(el);
        if (!el.hasAttribute("data-row-edge")) el.setAttribute("data-row-edge", "");
    });
    for (const stale of bar.querySelectorAll("[data-row-edge]")) if (!marked.has(stale)) stale.removeAttribute("data-row-edge");
}

/**
 * Keeps the bar's row-edge separators marked: again, one frame later, when the bar or its flow changes size (a resize,
 * a chrome zoom step, a row added), when an item changes size (a readout's width steps up: it can move a separator to
 * another row with the bar and its flow the size they were), when items come or go, and when its fit tier changes.
 */
export function useRowEdges(getBar: () => HTMLElement | undefined): void {
    onMount(() => {
        const bar = getBar();
        const flow = bar?.querySelector<HTMLElement>(".status-bar-flow");
        if (!bar || !flow) return;
        let frame: number | undefined;
        const sizes = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => schedule()) : undefined;
        // The items watched for their own size: the ones the last marking read.
        const watched = new Set<Element>();
        const watchItems = () => {
            if (!sizes) return;
            const now = new Set<Element>(flowItemsOf(bar));
            for (const el of watched) {
                if (now.has(el)) continue;
                sizes.unobserve(el);
                watched.delete(el);
            }
            for (const el of now) {
                if (watched.has(el)) continue;
                sizes.observe(el);
                watched.add(el);
            }
        };
        function schedule(): void {
            if (frame !== undefined) return;
            frame = requestAnimationFrame(() => {
                frame = undefined;
                markRowEdges(bar);
                watchItems();
            });
        }
        sizes?.observe(bar);
        sizes?.observe(flow);
        const changes = new MutationObserver(schedule);
        changes.observe(flow, { childList: true, subtree: true });
        changes.observe(bar, { attributes: true, attributeFilter: ["data-fit"] });
        schedule();
        onCleanup(() => {
            sizes?.disconnect();
            changes.disconnect();
            if (frame !== undefined) cancelAnimationFrame(frame);
        });
    });
}
