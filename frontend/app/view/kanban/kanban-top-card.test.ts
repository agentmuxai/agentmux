// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/** The card at the top of a stage's view stays there when the board goes from side by side to stacked and back. */

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useKeptTopCard } from "./kanban-top-card";

const CARD = 100;
const LIST = 200;

/**
 * A board of two stages of ten cards, with a layout jsdom lacks: side by side each list scrolls by itself, stacked
 * the board does. Every card is CARD tall, a view LIST tall.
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
    // What the content above the cards has grown by (negative: shrunk), as a long list measures its cards.
    let shift = 0;
    const lists = [...board.querySelectorAll<HTMLElement>(".kanban-column__list")];
    const rect = (top: number, height: number) => ({ top, bottom: top + height, height, left: 0, right: 0, width: 0, x: 0, y: top, toJSON: () => ({}) });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        const id = this.dataset.task;
        if (!id) return rect(0, LIST);
        const list = this.parentElement as HTMLElement;
        const before = stacked ? lists.indexOf(list) * 10 * CARD - board.scrollTop : -list.scrollTop;
        return rect(before + shift + Number(id.slice(1)) * CARD, CARD);
    });
    return { board, lists, stack: (on: boolean) => (stacked = on), grow: (by: number) => (shift = by) };
}

const scrolled = (el: HTMLElement, top: number) => {
    el.scrollTop = top;
    el.dispatchEvent(new Event("scroll"));
};

describe("the board's place across the switch of layouts", () => {
    let frames: FrameRequestCallback[];
    const flush = () => {
        while (frames.length) frames.shift()!(0);
    };
    beforeEach(() => {
        frames = [];
        vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => frames.push(f));
        vi.stubGlobal("cancelAnimationFrame", () => {});
        vi.stubGlobal("CSS", { escape: (s: string) => s });
    });
    afterEach(() => {
        document.body.innerHTML = "";
        vi.restoreAllMocks();
        vi.unstubAllGlobals();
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
});
