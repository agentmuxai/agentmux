// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A title cut short shows its full text on hover. One observer serves every card and reads after layout, so
// asking costs no layout of its own; the tooltip reads its attribute before a card could measure on hover.

import { createEffect, onCleanup } from "solid-js";

const texts = new WeakMap<Element, () => string>();
let watch: ResizeObserver | undefined;

function mark(el: HTMLElement) {
    const text = texts.get(el);
    if (text && el.scrollHeight > el.clientHeight + 1) el.dataset.hoverTip = text();
    else delete el.dataset.hoverTip;
}

export function tipWhenCut(el: HTMLElement, text: () => string): void {
    if (typeof ResizeObserver === "undefined") return;
    watch ??= new ResizeObserver((entries) => entries.forEach((e) => mark(e.target as HTMLElement)));
    texts.set(el, text);
    watch.observe(el);
    // New words in a box of the same size fire no resize.
    createEffect(() => {
        text();
        queueMicrotask(() => el.isConnected && mark(el));
    });
    onCleanup(() => watch?.unobserve(el));
}
