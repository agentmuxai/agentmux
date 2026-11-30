// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom
// A place a link just opened holds its pane's default focus until the mark ends or the person acts (#48887).

import { afterEach, describe, expect, it, vi } from "vitest";
import { focusHeldPlace, heldPaneFocus, holdPaneFocus } from "./link-focus";

function pane(): { row: HTMLElement; filter: HTMLInputElement } {
    document.body.innerHTML = `<div data-blockid="b1"><input data-pane-focus /><div class="row">entry</div></div>`;
    return { row: document.querySelector<HTMLElement>(".row")!, filter: document.querySelector<HTMLInputElement>("input")! };
}

afterEach(() => {
    vi.useRealTimers();
    document.dispatchEvent(new KeyboardEvent("keydown"));
    document.body.innerHTML = "";
});

describe("a link's place holds its pane's default focus", () => {
    it("gives the pane's focus to the place, not to the pane's first field, while the place is marked", () => {
        const { row, filter } = pane();
        holdPaneFocus(row);
        expect(focusHeldPlace("b1")).toBe(true);
        expect(document.activeElement).toBe(row);
        expect(document.activeElement).not.toBe(filter);
        expect(focusHeldPlace("other-pane")).toBe(false);
    });

    it("ends when the mark does", () => {
        vi.useFakeTimers();
        const { row } = pane();
        holdPaneFocus(row, 3000);
        vi.advanceTimersByTime(2999);
        expect(heldPaneFocus("b1")).toBe(row);
        vi.advanceTimersByTime(1);
        expect(heldPaneFocus("b1")).toBeNull();
    });

    it("ends at the person's next key or press on a control, and when the place is gone", () => {
        const { row, filter } = pane();
        holdPaneFocus(row);
        document.dispatchEvent(new KeyboardEvent("keydown"));
        expect(heldPaneFocus("b1")).toBeNull();
        holdPaneFocus(row);
        filter.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        expect(heldPaneFocus("b1")).toBeNull();
        holdPaneFocus(row);
        row.remove();
        expect(focusHeldPlace("b1")).toBe(false);
    });

    it("survives a press that only selects the pane (its header, its empty space, the place itself)", () => {
        const { row } = pane();
        const header = document.createElement("div");
        document.querySelector("[data-blockid]")!.prepend(header);
        holdPaneFocus(row);
        header.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        row.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        expect(focusHeldPlace("b1")).toBe(true);
        expect(document.activeElement).toBe(row);
    });

    it("holds nothing for a place outside a pane", () => {
        const loose = document.createElement("div");
        document.body.append(loose);
        holdPaneFocus(loose);
        expect(focusHeldPlace("b1")).toBe(false);
    });
});
