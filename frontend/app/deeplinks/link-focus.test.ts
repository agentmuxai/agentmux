// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom
// A place a link just opened holds its pane's default focus until the mark ends or the person acts (#48887).

import { afterEach, describe, expect, it, vi } from "vitest";
import { claimPaneFocus, focusClaimedAway, focusHeldPlace, heldPaneFocus, holdPaneFocus, releasePaneFocus } from "./link-focus";

function pane(): { row: HTMLElement; filter: HTMLInputElement } {
    document.body.innerHTML = `<div data-blockid="b1"><input id="b1-dummy-focus" /><input data-pane-focus /><div class="row">entry</div></div>`;
    return { row: document.querySelector<HTMLElement>(".row")!, filter: document.querySelector<HTMLInputElement>("input[data-pane-focus]")! };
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

    it("while pending gives the pane's focus to the pane itself, and a field asking on open waits (F2, F4)", () => {
        const { row, filter } = pane();
        claimPaneFocus("b1");
        expect(focusHeldPlace("b1")).toBe(true);
        expect(document.activeElement?.id).toBe("b1-dummy-focus");
        expect(focusClaimedAway(filter)).toBe(true);
        // The view shows the place: it holds the pane, and a field inside the place may focus.
        holdPaneFocus(row);
        expect(focusClaimedAway(filter)).toBe(true);
        expect(focusClaimedAway(row)).toBe(false);
        // A claim that comes after the place is shown leaves the place's hold.
        claimPaneFocus("b1");
        expect(heldPaneFocus("b1")).toBe(row);
    });

    it("ends a pending claim no view resolves after 2 s, and at once when the view releases it (D2, F5)", () => {
        vi.useFakeTimers();
        const { filter } = pane();
        claimPaneFocus("b1");
        vi.advanceTimersByTime(1999);
        expect(focusClaimedAway(filter)).toBe(true);
        vi.advanceTimersByTime(1);
        expect(focusClaimedAway(filter)).toBe(false);
        claimPaneFocus("b1");
        releasePaneFocus("b1");
        expect(focusHeldPlace("b1")).toBe(false);
    });
});
