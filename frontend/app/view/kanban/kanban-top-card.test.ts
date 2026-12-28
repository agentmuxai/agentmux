// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/** The card at the top of a stage's view stays there when its column changes width, and across the switch of layouts. */

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useKeptTopCard } from "./kanban-top-card";

const CARD = 100;
const LIST = 200;

/**
 * A board of two stages of ten cards, with a layout jsdom lacks: side by side each list scrolls by itself, stacked
 * the board does. Every card is CARD tall until `reflow` says otherwise, a view LIST tall.
 */
function makeBoard() {
    const board = document.createElement("div");
    board.innerHTML = ["a", "b"]
        .map(
            (stage) =>
                `<section data-stage-id="${stage}"><div class="kanban-column__list">${Array.from({ length: 10 }, (_, i) => `<div data-task="${stage}${i}"></div>`).join("")}</div></section>`
        )
        .join("");
    document.body.append(board);
    let stacked = false;
    const lists = [...board.querySelectorAll<HTMLElement>(".kanban-column__list")];
    // What the content above the cards has grown by (negative: shrunk), as a long list measures its cards.
    let shift = 0;
    let tall = CARD;
    // Stacked, the page can draw a later stage first (Needs you, by CSS order).
    let drawn = lists;
    const rect = (top: number, height: number) => ({ top, bottom: top + height, height, left: 0, right: 0, width: 0, x: 0, y: top, toJSON: () => ({}) });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        const id = this.dataset.task;
        if (!id) return rect(0, LIST);
        const list = this.parentElement as HTMLElement;
        const before = stacked ? drawn.indexOf(list) * 10 * tall - board.scrollTop : -list.scrollTop;
        return rect(before + shift + Number(id.slice(1)) * tall, tall);
    });
    return {
        board,
        lists,
        stack: (on: boolean) => (stacked = on),
        grow: (by: number) => (shift = by),
        reflow: (height: number) => (tall = height),
        reverse: () => (drawn = [...lists].reverse()),
    };
}

const scrolled = (el: HTMLElement, top: number) => {
    el.scrollTop = top;
    el.dispatchEvent(new Event("scroll"));
};

describe("the board's place across the switch of layouts", () => {
    let frames: FrameRequestCallback[];
    let observers: Set<() => void>;
    /** The scrolling stops, then every frame asked for runs. */
    const flush = () => {
        vi.advanceTimersByTime(100);
        while (frames.length) frames.shift()!(0);
    };
    beforeEach(() => {
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
        frames = [];
        const cancelled = new Set<number>();
        let asked = 0;
        vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => {
            const id = ++asked;
            frames.push((at) => void (cancelled.has(id) || f(at)));
            return id;
        });
        vi.stubGlobal("cancelAnimationFrame", (id: number) => cancelled.add(id));
        vi.stubGlobal("CSS", { escape: (s: string) => s });
        observers = new Set();
        vi.stubGlobal(
            "ResizeObserver",
            class {
                constructor(private told: () => void) {}
                observe = () => observers.add(this.told);
                unobserve = () => {};
                disconnect = () => observers.delete(this.told);
            }
        );
    });
    afterEach(() => {
        document.body.innerHTML = "";
        vi.restoreAllMocks();
        vi.unstubAllGlobals();
        vi.useRealTimers();
    });

    function mount() {
        const made = makeBoard();
        const [narrow, setNarrow] = createSignal(false);
        const { kept, dispose } = createRoot((dispose) => ({ kept: useKeptTopCard(() => made.board, narrow), dispose }));
        /** Switches the layout as the page does: a stacked list no longer scrolls, the board starts where it was. */
        const to = (stacked: boolean) => {
            made.stack(stacked);
            setNarrow(stacked);
        };
        return { ...made, kept, dispose, to };
    }

    it("shows the same card at the top when the columns stack, and each column's again side by side", () => {
        const { board, lists, kept, dispose, to } = mount();
        scrolled(lists[0], 3 * CARD);
        flush();
        scrolled(lists[1], 5 * CARD);
        flush();

        to(true);
        // Drawn wherever the view is until it is back at the top.
        expect(kept("b")).toBe("b5");
        flush();
        // The stage scrolled last: card b5, below the ten cards of the stage before it.
        expect(board.scrollTop).toBe(15 * CARD);
        expect(kept("b")).toBeUndefined();

        // The lists lost their place while stacked.
        lists[0].scrollTop = 0;
        lists[1].scrollTop = 0;
        to(false);
        flush();
        expect(lists.map((l) => l.scrollTop)).toEqual([3 * CARD, 5 * CARD]);
        dispose();
    });

    it("keeps putting the card back while the content above it is still changing height", () => {
        const { board, lists, grow, dispose, to } = mount();
        scrolled(lists[0], 3 * CARD);
        flush();
        to(true);
        // Placed, then seen to be in place, before the list above measures its cards.
        frames.shift()!(0);
        frames.shift()!(0);
        grow(-25);
        flush();
        expect(board.scrollTop).toBe(3 * CARD - 25);
        dispose();
    });

    it("does not take the board's sideways scroll, side by side, for a scroll of the first column", () => {
        const { board, lists, dispose, to } = mount();
        scrolled(lists[1], 5 * CARD);
        flush();
        board.scrollLeft = 80;
        board.dispatchEvent(new Event("scroll"));
        flush();
        to(true);
        flush();
        expect(board.scrollTop).toBe(15 * CARD);
        dispose();
    });

    it("puts the card back before the switched layout is first painted", () => {
        const { board, lists, dispose, to } = mount();
        scrolled(lists[1], 5 * CARD);
        flush();
        to(true);
        // No animation frame has run: a resize observer's notice is what comes before the paint.
        observers.forEach((told) => told());
        expect(board.scrollTop).toBe(15 * CARD);
        flush();
        // Only the watch on the scrolled columns' width is left.
        expect(observers.size).toBe(1);
        dispose();
    });

    it("goes on putting it back while the pane is still changing width", () => {
        const { board, lists, grow, dispose, to } = mount();
        let width = 300;
        Object.defineProperty(board, "clientWidth", { configurable: true, get: () => width });
        scrolled(lists[0], 3 * CARD);
        flush();
        to(true);
        for (let i = 0; i < 20; i++) {
            width -= 5;
            frames.shift()?.(0);
        }
        grow(-25);
        flush();
        expect(board.scrollTop).toBe(3 * CARD - 25);
        dispose();
    });

    it("remembers the card that is highest on the stacked board, not the first in the page", () => {
        const { board, lists, reverse, dispose, to } = mount();
        scrolled(lists[0], 3 * CARD);
        flush();
        reverse();
        to(true);
        flush();
        // Stage b is drawn first: two cards down the board is b2, though a's cards come first in the page.
        scrolled(board, 2 * CARD);
        flush();
        lists[0].scrollTop = 0;
        lists[1].scrollTop = 0;
        to(false);
        flush();
        expect(lists.map((l) => l.scrollTop)).toEqual([3 * CARD, 2 * CARD]);
        dispose();
    });

    it("shows the column scrolled before when the last one is folded once stacked", () => {
        const { board, lists, dispose, to } = mount();
        scrolled(lists[1], 5 * CARD);
        flush();
        scrolled(lists[0], 3 * CARD);
        flush();
        // Merged and Released are folded in the stacked layout: their cards are not drawn.
        lists[0].innerHTML = "";
        to(true);
        flush();
        expect(board.scrollTop).toBe(15 * CARD);
        dispose();
    });

    it("looks for the top card once, when the scrolling has stopped, not at every scroll", () => {
        const { lists, dispose } = mount();
        const looks = vi.spyOn(lists[0], "querySelectorAll");
        for (let i = 1; i <= 50; i++) {
            scrolled(lists[0], i * 4);
            frames.shift()?.(0);
            vi.advanceTimersByTime(16);
        }
        expect(looks).not.toHaveBeenCalled();
        vi.advanceTimersByTime(100);
        expect(looks).toHaveBeenCalledTimes(1);
        dispose();
    });

    it("keeps both columns when the second is scrolled before the first was looked at", () => {
        const { lists, dispose, to } = mount();
        scrolled(lists[1], 5 * CARD);
        scrolled(lists[0], 3 * CARD);
        flush();
        to(true);
        flush();
        lists[0].scrollTop = 0;
        lists[1].scrollTop = 0;
        to(false);
        flush();
        expect(lists.map((l) => l.scrollTop)).toEqual([3 * CARD, 5 * CARD]);
        dispose();
    });

    it("keeps the last look when the layout switches before the scrolling has stopped", () => {
        const { board, lists, dispose, to } = mount();
        scrolled(lists[0], 3 * CARD);
        flush();
        // Not looked at yet, and the layout it happened in is gone by the time it could be.
        scrolled(lists[0], 6 * CARD);
        to(true);
        flush();
        expect(board.scrollTop).toBe(3 * CARD);
        dispose();
    });

    it("follows a scroll made while stacked", () => {
        const { board, lists, dispose, to } = mount();
        scrolled(lists[0], 3 * CARD);
        flush();
        to(true);
        flush();
        scrolled(board, 7 * CARD);
        flush();
        to(false);
        flush();
        expect(lists[0].scrollTop).toBe(7 * CARD);
        dispose();
    });

    it("moves nothing on a board nobody has scrolled", () => {
        const { board, lists, kept, dispose, to } = mount();
        to(true);
        flush();
        expect(board.scrollTop).toBe(0);
        expect(kept("a")).toBeUndefined();
        to(false);
        flush();
        expect(lists.map((l) => l.scrollTop)).toEqual([0, 0]);
        dispose();
    });

    /** Gives `el` a width, and returns a way to change it as a resize of the pane does, telling the observers. */
    function sized(el: HTMLElement) {
        let width = 300;
        Object.defineProperty(el, "clientWidth", { configurable: true, get: () => width });
        return (next: number) => {
            width = next;
            observers.forEach((told) => told());
        };
    }

    it("keeps the same point of the same card in view when its column changes width", () => {
        const { lists, grow, reflow, dispose } = mount();
        const resize = sized(lists[0]);
        // A third of the way into card a3.
        scrolled(lists[0], 3 * CARD + 30);
        flush();
        // Wider: the cards are shorter and the content above has shrunk.
        reflow(50);
        grow(-20);
        resize(400);
        // Placed before anything is painted.
        expect(lists[0].scrollTop).toBe(3 * 50 - 20 + 15);
        flush();
        reflow(CARD);
        grow(0);
        resize(300);
        flush();
        expect(lists[0].scrollTop).toBe(3 * CARD + 30);
        dispose();
    });

    it("keeps it on the stacked board too", () => {
        const { board, lists, grow, dispose, to } = mount();
        const resize = sized(board);
        scrolled(lists[0], 0);
        flush();
        to(true);
        flush();
        scrolled(board, 4 * CARD + 40);
        flush();
        grow(60);
        resize(250);
        flush();
        expect(board.scrollTop).toBe(4 * CARD + 100);
        dispose();
    });

    it("does not take the scroll a new width causes for the person's, when it hears of the width late", () => {
        const { board, lists, stack, dispose, to } = mount();
        let width = 300;
        Object.defineProperty(board, "clientWidth", { configurable: true, get: () => width });
        to(true);
        scrolled(board, 4 * CARD);
        flush();
        // Widened behind another tab: the page resets the stacked board's scroll, and no observer has been told yet.
        width = 900;
        stack(false);
        scrolled(board, 0);
        flush();

        to(false);
        observers.forEach((told) => told());
        flush();
        expect(lists[0].scrollTop).toBe(4 * CARD);
        dispose();
    });

    const wheel = (el: HTMLElement) => el.dispatchEvent(new Event("wheel", { bubbles: true }));

    it("puts back only the column whose width changed, and keeps a scroll under way in another", () => {
        const { lists, grow, dispose } = mount();
        const resize = sized(lists[0]);
        sized(lists[1]);
        scrolled(lists[0], 3 * CARD);
        scrolled(lists[1], 5 * CARD);
        flush();
        // Still wheeling the second column, not yet looked at, when the first one gets wider.
        wheel(lists[1]);
        scrolled(lists[1], 7 * CARD);
        grow(-25);
        resize(400);
        flush();
        expect(lists.map((l) => l.scrollTop)).toEqual([3 * CARD - 25, 7 * CARD]);
        dispose();
    });

    it("stops putting the card back as soon as the person's hand is on it, and their scroll counts", () => {
        const { lists, grow, dispose } = mount();
        const resize = sized(lists[0]);
        scrolled(lists[0], 3 * CARD);
        flush();
        resize(400);
        wheel(lists[0]);
        scrolled(lists[0], 6 * CARD);
        flush();
        expect(lists[0].scrollTop).toBe(6 * CARD);
        grow(-25);
        resize(500);
        flush();
        expect(lists[0].scrollTop).toBe(6 * CARD - 25);
        dispose();
    });

    it("does not put back the column their hand is scrolling", () => {
        const { lists, dispose } = mount();
        const resize = sized(lists[0]);
        scrolled(lists[0], 3 * CARD);
        flush();
        wheel(lists[0]);
        scrolled(lists[0], 6 * CARD);
        resize(400);
        flush();
        expect(lists[0].scrollTop).toBe(6 * CARD);
        dispose();
    });

    it("lets their hand take over after a switch of layouts too", () => {
        const { board, lists, dispose, to } = mount();
        scrolled(lists[0], 3 * CARD);
        flush();
        to(true);
        wheel(board);
        scrolled(board, 9 * CARD);
        flush();
        expect(board.scrollTop).toBe(9 * CARD);
        dispose();
    });

    it("keeps a column it put back after a switch, at a later width too", () => {
        const { board, lists, grow, dispose, to } = mount();
        const resize = sized(lists[0]);
        to(true);
        scrolled(board, 4 * CARD);
        flush();
        to(false);
        flush();
        grow(-25);
        resize(400);
        flush();
        expect(lists[0].scrollTop).toBe(4 * CARD - 25);
        dispose();
    });

    it("leaves a column that is at its start there", () => {
        const { lists, grow, dispose } = mount();
        const resize = sized(lists[0]);
        scrolled(lists[0], 3 * CARD);
        flush();
        scrolled(lists[0], 0);
        flush();
        // Something above the first card grew.
        grow(20);
        resize(200);
        flush();
        expect(lists[0].scrollTop).toBe(0);
        dispose();
    });

    it("moves nothing when a column is resized without changing width", () => {
        const { lists, grow, dispose } = mount();
        const resize = sized(lists[0]);
        scrolled(lists[0], 3 * CARD);
        flush();
        grow(-25);
        resize(300);
        flush();
        expect(lists[0].scrollTop).toBe(3 * CARD);
        dispose();
    });
});
