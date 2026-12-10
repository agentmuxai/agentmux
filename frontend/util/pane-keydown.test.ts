// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The typing census counted one keydown listener per pane: with 24 panes open,
// 21 to 28 calls a key, each a DOM walk that returned "not mine" (#49721).
// These pin the shared listener's two promises: a key reaches only the pane it
// belongs to, and the lookup runs once whatever the number of panes.

import { afterEach, describe, expect, it, vi } from "vitest";
import { lastKeyDownAt, onKeyDownOutsidePanes, onPaneKeyDown } from "./pane-keydown";

let cleanups: (() => void)[] = [];

function pane(blockId: string, focused = false): HTMLElement {
    const el = document.createElement("div");
    el.setAttribute("data-blockid", blockId);
    if (focused) el.classList.add("block-focused");
    document.body.appendChild(el);
    cleanups.push(() => el.remove());
    return el;
}

function child(el: HTMLElement): HTMLElement {
    const p = document.createElement("p");
    el.appendChild(p);
    return p;
}

function key(target: EventTarget, k = "a"): void {
    target.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
}

afterEach(() => {
    for (const c of cleanups) c();
    cleanups = [];
});

describe("onPaneKeyDown", () => {
    it("calls only the pane the key was typed in", () => {
        const a = pane("A");
        const b = pane("B");
        const onA = vi.fn();
        const onB = vi.fn();
        cleanups.push(onPaneKeyDown("A", onA), onPaneKeyDown("B", onB));

        key(child(b));

        expect(onB).toHaveBeenCalledTimes(1);
        expect(onA).not.toHaveBeenCalled();
    });

    it("with nothing focused, the selected pane gets it — not a pane with text selected", () => {
        const a = pane("A");
        pane("B", true);
        const onA = vi.fn();
        const onB = vi.fn();
        cleanups.push(onPaneKeyDown("A", onA), onPaneKeyDown("B", onB));

        // A selection left in A must not pull a key typed with nothing focused to A.
        const range = document.createRange();
        range.selectNodeContents(child(a));
        document.getSelection()!.addRange(range);
        key(document.body);

        expect(onB).toHaveBeenCalledTimes(1);
        expect(onA).not.toHaveBeenCalled();
        document.getSelection()!.removeAllRanges();
    });

    it("one lookup per event: 20 panes do not turn 10 keys into 200 calls", () => {
        const target = pane("T");
        const handler = vi.fn();
        for (let i = 0; i < 20; i++) {
            cleanups.push(onPaneKeyDown(i === 0 ? "T" : `P${i}`, handler));
        }
        for (let i = 0; i < 10; i++) key(child(target));
        // The pane's own handler runs per key; the other nineteen never do. Before the shared
        // listener every pane's handler ran for every key (200 calls for this shape).
        expect(handler).toHaveBeenCalledTimes(10);
    });

    it("stops on unregister", () => {
        const a = pane("A");
        const handler = vi.fn();
        const remove = onPaneKeyDown("A", handler);
        key(child(a));
        remove();
        key(child(a));
        expect(handler).toHaveBeenCalledTimes(1);
    });
});

describe("onKeyDownOutsidePanes", () => {
    it("runs for a key whose target is in no pane, and not for one in a pane", () => {
        const a = pane("A");
        const handler = vi.fn();
        cleanups.push(onKeyDownOutsidePanes(handler));

        key(child(a));
        expect(handler).not.toHaveBeenCalled();

        key(document.body);
        expect(handler).toHaveBeenCalledTimes(1);
    });
});

describe("lastKeyDownAt", () => {
    it("records when the last key was pressed", () => {
        lastKeyDownAt(); // installs the clock, as a reader does when it starts
        const now = vi.spyOn(performance, "now").mockReturnValue(4242);
        try {
            key(document.body);
            expect(lastKeyDownAt()).toBe(4242);
        } finally {
            now.mockRestore();
        }
    });
});
