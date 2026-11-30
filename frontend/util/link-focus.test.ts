// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom
// A place a link just opened holds its pane's default focus until the mark ends or the person acts (#48887).

import { afterEach, describe, expect, it, vi } from "vitest";
import { claimPaneFocus, focusClaimedAway, focusHeldPlace, heldPaneFocus, holdPaneFocus, onClaimEnded, readClaimStamps, releasePaneFocus } from "./link-focus";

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

    it("ends at the person's next key or press on a control", () => {
        const { row, filter } = pane();
        holdPaneFocus(row);
        document.dispatchEvent(new KeyboardEvent("keydown"));
        expect(heldPaneFocus("b1")).toBeNull();
        holdPaneFocus(row);
        filter.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        expect(heldPaneFocus("b1")).toBeNull();
    });

    it("is pending again when a re-render takes the place off the page, until the view shows it anew, and ends with the mark", () => {
        vi.useFakeTimers();
        const { row, filter } = pane();
        holdPaneFocus(row, 3000);
        row.remove();
        expect(focusHeldPlace("b1")).toBe(true);
        expect(document.activeElement?.id).toBe("b1-dummy-focus");
        expect(focusClaimedAway(filter)).toBe(true);
        const again = document.createElement("div");
        document.querySelector("[data-blockid]")!.append(again);
        holdPaneFocus(again, 3000);
        expect(heldPaneFocus("b1")).toBe(again);
        again.remove();
        vi.advanceTimersByTime(3000);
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

    describe("a claim that ends without a place gives the pane its default focus back (F2, F5)", () => {
        const give = vi.fn((id: string) => document.querySelector<HTMLInputElement>(`[data-blockid="${id}"] [data-pane-focus]`)?.focus());
        afterEach(() => {
            give.mockClear();
            onClaimEnded(() => {});
        });
        /** A pending claim on a selected pane: its focus is parked on the pane's hidden input. */
        function parked(): { row: HTMLElement; filter: HTMLInputElement } {
            vi.useFakeTimers();
            vi.advanceTimersByTime(1);
            onClaimEnded(give);
            const p = pane();
            claimPaneFocus("b1");
            focusHeldPlace("b1");
            expect(document.activeElement?.id).toBe("b1-dummy-focus");
            return p;
        }

        it("when the view releases it (a place that is missing): the filter takes the caret", () => {
            const { filter } = parked();
            releasePaneFocus("b1");
            expect(give).toHaveBeenCalledWith("b1");
            expect(document.activeElement).toBe(filter);
        });

        it("when 2 s pass with no place shown", () => {
            const { filter } = parked();
            vi.advanceTimersByTime(1999);
            expect(give).not.toHaveBeenCalled();
            vi.advanceTimersByTime(2);
            expect(document.activeElement).toBe(filter);
        });

        it("not when the place was shown, the person pressed a key, or the focus has left the pane", () => {
            const { row } = parked();
            holdPaneFocus(row);
            vi.advanceTimersByTime(2001);
            expect(give).not.toHaveBeenCalled();
            document.dispatchEvent(new KeyboardEvent("keydown"));

            vi.advanceTimersByTime(1);
            claimPaneFocus("b1");
            focusHeldPlace("b1");
            document.dispatchEvent(new KeyboardEvent("keydown"));
            releasePaneFocus("b1");
            expect(give).not.toHaveBeenCalled();

            vi.advanceTimersByTime(1);
            claimPaneFocus("b1");
            focusHeldPlace("b1");
            (document.activeElement as HTMLElement).blur();
            releasePaneFocus("b1");
            expect(give).not.toHaveBeenCalled();
        });
    });

    describe("a new pane's claim, written with its place (F1)", () => {
        const stamps = new Map<string, number>();
        afterEach(() => {
            stamps.clear();
            readClaimStamps(() => undefined);
        });
        /** A pane a link has just made, with the time of the ask in its meta, before the resolver knows its id. */
        // Each new pane's ask at a time of its own: two tests started in the same millisecond would give the second the
        // stamp the first already settled.
        let askedAt = Date.now() + 60_000;
        function newPane(): { row: HTMLElement; filter: HTMLInputElement } {
            vi.useFakeTimers();
            vi.setSystemTime((askedAt += 60_000));
            readClaimStamps((id) => stamps.get(id));
            stamps.set("b1", Date.now());
            return pane();
        }

        it("claims the pane from its first moment: the pane's focus goes to the pane, a field asking on open waits", () => {
            const { filter } = newPane();
            expect(focusHeldPlace("b1")).toBe(true);
            expect(document.activeElement?.id).toBe("b1-dummy-focus");
            expect(focusClaimedAway(filter)).toBe(true);
            expect(focusHeldPlace("b2")).toBe(false);
        });

        it("is taken over by the place, which is not pending again once its hold ends", () => {
            const { row, filter } = newPane();
            holdPaneFocus(row, 500);
            expect(heldPaneFocus("b1")).toBe(row);
            vi.advanceTimersByTime(500);
            expect(focusClaimedAway(filter)).toBe(false);
        });

        it("ends after 2 s, when released, and at the person's key", () => {
            const { filter } = newPane();
            vi.advanceTimersByTime(1999);
            expect(focusClaimedAway(filter)).toBe(true);
            vi.advanceTimersByTime(1);
            expect(focusClaimedAway(filter)).toBe(false);

            stamps.set("b1", Date.now());
            releasePaneFocus("b1");
            expect(focusClaimedAway(filter)).toBe(false);

            vi.advanceTimersByTime(1);
            stamps.set("b1", Date.now());
            expect(focusClaimedAway(filter)).toBe(true);
            vi.advanceTimersByTime(1);
            document.dispatchEvent(new KeyboardEvent("keydown"));
            expect(focusClaimedAway(filter)).toBe(false);
        });
    });
});
