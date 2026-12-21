// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The toolbar stacks below this width, in the bar's own CSS px. Same number as
 *  `$browser-nav-stack-below` in browser-view.scss. */
export const TOOLBAR_STACK_BELOW_PX = 388;

const SLOTS = {
    nav: ".browser-nav-group--nav",
    bookmarks: ".browser-nav-group--bookmarks",
    break: ".browser-nav-break",
    address: ".browser-address-wrap",
    profile: ".browser-nav-group--profile",
} as const;

type Slot = keyof typeof SLOTS;

/** Wide: the source order, Back first. Wrapped: the address field, then Bookmarks, then the buttons. */
export function toolbarSlotOrder(stacked: boolean): readonly Slot[] {
    return stacked
        ? ["address", "bookmarks", "break", "nav", "profile"]
        : ["nav", "bookmarks", "break", "address", "profile"];
}

/** Move the grid's own children into tab order. The child that holds focus stays put: moving it would blur the
 *  address field, drop an IME composition, close suggestions and select the whole value on the way back.
 *  False when the row has not been built yet. */
export function placeToolbarChildren(grid: HTMLElement, stacked: boolean): boolean {
    const order = toolbarSlotOrder(stacked).map((slot) => grid.querySelector(`:scope > ${SLOTS[slot]}`));
    if (order.some((node) => !(node instanceof HTMLElement))) return false;
    const nodes = order as HTMLElement[];
    if (nodes.every((node, index) => grid.children[index] === node)) return true;
    const active = document.activeElement;
    const anchor = active instanceof Node ? nodes.find((node) => node === active || node.contains(active)) : undefined;
    if (!anchor) {
        for (const node of nodes) grid.appendChild(node);
        return true;
    }
    const at = nodes.indexOf(anchor);
    for (const node of nodes.slice(0, at)) grid.insertBefore(node, anchor);
    let after: ChildNode | null = anchor.nextSibling;
    for (const node of nodes.slice(at + 1)) {
        if (node === after) {
            after = node.nextSibling;
            continue;
        }
        grid.insertBefore(node, after);
    }
    return true;
}

/** Keep the tab order matched to the row layout. `clientWidth` is the bar's own px, so chrome zoom is already in it. */
export function watchToolbarOrder(bar: HTMLElement, grid: HTMLElement): () => void {
    let stacked: boolean | undefined;
    const apply = () => {
        const width = bar.clientWidth;
        if (width <= 0) return;
        const next = width < TOOLBAR_STACK_BELOW_PX;
        if (next === stacked) return;
        if (!placeToolbarChildren(grid, next)) return;
        stacked = next;
    };
    apply();
    if (typeof ResizeObserver === "undefined") return () => {};
    const observer = new ResizeObserver(apply);
    observer.observe(bar);
    return () => observer.disconnect();
}

/** One bar's tab-order watch. The ref can run before the grid is in the bar, so the watch starts on a microtask.
 *  `release` drops a watch that has not started yet, and the one that has. */
export function toolbarOrderBinding(): { bind: (grid: HTMLDivElement) => void; release: () => void } {
    let stop = () => {};
    const bind = (grid: HTMLDivElement) => {
        let current = () => {};
        let cancelled = false;
        stop();
        stop = () => {
            cancelled = true;
            current();
        };
        queueMicrotask(() => {
            if (cancelled || !grid.isConnected) return;
            const bar = grid.closest(".browser-nav-bar");
            if (!(bar instanceof HTMLElement)) return;
            current = watchToolbarOrder(bar, grid);
        });
    };
    return { bind, release: () => stop() };
}
