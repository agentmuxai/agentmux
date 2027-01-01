// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A title cut short shows its full text on hover. One observer serves every card and reads after layout, so
// asking costs no layout of its own; the tooltip reads its attribute before a card could measure on hover.

import { createEffect, createMemo, on, onCleanup } from "solid-js";

const texts = new WeakMap<Element, () => string>();
const reworded = new Set<HTMLElement>();
let watch: ResizeObserver | undefined;

// All reads, then all writes: a write between two reads would lay the board out again for each card.
function mark(els: HTMLElement[]) {
    const cut = els.map((el) => el.isConnected && el.scrollHeight > el.clientHeight + 1);
    els.forEach((el, i) => {
        const text = texts.get(el);
        if (cut[i] && text) el.dataset.hoverTip = text();
        else delete el.dataset.hoverTip;
    });
}

function markReworded() {
    const els = [...reworded];
    reworded.clear();
    mark(els);
}

export function tipWhenCut(el: HTMLElement, text: () => string): void {
    if (typeof ResizeObserver === "undefined") return;
    watch ??= new ResizeObserver((entries) => mark(entries.map((e) => e.target as HTMLElement)));
    const words = createMemo(text);
    texts.set(el, words);
    watch.observe(el);
    // The observer fires once by itself; only new words in a box of the same size need asking again.
    createEffect(
        on(
            words,
            () => {
                if (reworded.size === 0) requestAnimationFrame(markReworded);
                reworded.add(el);
            },
            { defer: true }
        )
    );
    onCleanup(() => {
        watch?.unobserve(el);
        // No frame runs in a hidden window: a removed card must not wait in the set for one.
        reworded.delete(el);
    });
}
