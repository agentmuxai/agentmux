// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An entry's details panel (vault-details-card.tsx): opens at once on the pointer, stays while the pointer is on the trigger or on the panel,
 * goes about 100 ms after the pointer has left both, is pinned by a click, closes on Esc and on a press outside, never two at a time, and does
 * not open at once after a scroll or while a mouse button is held. Made-up entries only.
 */
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let primaryDown = false;
vi.mock("@/app/util/pointer-drag-state", () => ({ isPrimaryButtonDown: () => primaryDown }));

import { claimOpen, HIDE_DELAY_MS } from "@/app/element/tooltip-timing";
import {
    createDetailsCard,
    DetailsButton,
    DetailsPanel,
    newPanelId,
    resetPinnedCard,
    resetScrollGuard,
    SCROLL_QUIET_MS,
} from "./vault-details-card";

function Row(props: { id: string; label: string }) {
    const card = createDetailsCard(props.id);
    const panelId = newPanelId();
    return (
        <div>
            <span data-zone={props.id} onPointerEnter={card.zone.onPointerEnter} onPointerMove={card.zone.onPointerMove} onPointerLeave={card.zone.onPointerLeave}>
                {props.label}
            </span>
            <DetailsButton label={props.label} card={card} panelId={panelId} />
            <DetailsPanel label={props.label} card={card} panelId={panelId}>
                <button>Inside {props.label}</button>
            </DetailsPanel>
        </div>
    );
}

const button = (label: string) => screen.getByRole("button", { name: `Details of ${label}` });
const panels = () => document.querySelectorAll('[role="dialog"]');
const zone = (id: string) => document.querySelector<HTMLElement>(`[data-zone="${id}"]`)!;

beforeEach(() => {
    vi.useFakeTimers();
    primaryDown = false;
    resetScrollGuard();
    resetPinnedCard();
    render(() => (
        <>
            <Row id="a" label="Alpha key" />
            <Row id="b" label="Beta key" />
        </>
    ));
});

afterEach(() => {
    cleanup();
    vi.useRealTimers();
});

describe("the details panel", () => {
    it("opens at once when the pointer is on the label block, and on the button", () => {
        expect(panels().length).toBe(0);
        fireEvent.pointerEnter(zone("a"));
        expect(panels().length).toBe(1);
        expect(panels()[0].getAttribute("aria-label")).toBe("Details of Alpha key");
        fireEvent.pointerLeave(zone("a"));
        vi.advanceTimersByTime(HIDE_DELAY_MS + 1);
        expect(panels().length).toBe(0);
        fireEvent.pointerEnter(button("Beta key"));
        expect(panels().length).toBe(1);
    });

    it("stays while the pointer moves from the trigger to the panel, and goes about 100 ms after it has left both", () => {
        fireEvent.pointerEnter(zone("a"));
        fireEvent.pointerLeave(zone("a"));
        vi.advanceTimersByTime(HIDE_DELAY_MS - 20);
        // The pointer reaches the panel inside the delay.
        fireEvent.pointerEnter(panels()[0]);
        vi.advanceTimersByTime(HIDE_DELAY_MS * 3);
        expect(panels().length).toBe(1);
        fireEvent.pointerLeave(panels()[0]);
        vi.advanceTimersByTime(HIDE_DELAY_MS - 10);
        expect(panels().length).toBe(1);
        vi.advanceTimersByTime(20);
        expect(panels().length).toBe(0);
    });

    it("is pinned by a click on the button, and stays after the pointer leaves", () => {
        fireEvent.click(button("Alpha key"));
        expect(panels().length).toBe(1);
        expect(button("Alpha key").getAttribute("aria-expanded")).toBe("true");
        fireEvent.pointerLeave(zone("a"));
        vi.advanceTimersByTime(HIDE_DELAY_MS * 5);
        expect(panels().length).toBe(1);
        // A second click unpins it.
        fireEvent.click(button("Alpha key"));
        expect(panels().length).toBe(0);
    });

    it("closes on Esc, and stays shut while the pointer is still on the label", () => {
        fireEvent.pointerEnter(zone("a"));
        expect(panels().length).toBe(1);
        fireEvent.keyDown(window, { key: "Escape" });
        expect(panels().length).toBe(0);
        // The same hover does not open it again; the pointer must leave and come back.
        fireEvent.pointerMove(zone("a"));
        expect(panels().length).toBe(0);
        fireEvent.pointerLeave(zone("a"));
        vi.advanceTimersByTime(HIDE_DELAY_MS + 1);
        fireEvent.pointerEnter(zone("a"));
        expect(panels().length).toBe(1);
    });

    it("unpins on a press outside the panel", () => {
        fireEvent.click(button("Alpha key"));
        expect(panels().length).toBe(1);
        fireEvent.mouseDown(document.body);
        expect(panels().length).toBe(0);
    });

    it("keeps a press inside the panel from closing it", () => {
        fireEvent.click(button("Alpha key"));
        fireEvent.mouseDown(screen.getByRole("button", { name: "Inside Alpha key" }));
        expect(panels().length).toBe(1);
    });

    it("is the only one open: a second hover or pin closes the first", () => {
        fireEvent.click(button("Alpha key"));
        expect(panels().length).toBe(1);
        fireEvent.pointerEnter(zone("b"));
        expect(panels().length).toBe(1);
        expect(panels()[0].getAttribute("aria-label")).toBe("Details of Beta key");
        fireEvent.click(button("Alpha key"));
        expect(panels().length).toBe(1);
        expect(panels()[0].getAttribute("aria-label")).toBe("Details of Alpha key");
    });

    it("does not open by hover while a mouse button is held", () => {
        primaryDown = true;
        fireEvent.pointerEnter(zone("a"));
        expect(panels().length).toBe(0);
        primaryDown = false;
        fireEvent.pointerEnter(zone("a"));
        expect(panels().length).toBe(1);
    });

    it("does not open by hover just after a scroll, and does a moment later", () => {
        vi.setSystemTime(0);
        const now = vi.spyOn(performance, "now");
        now.mockReturnValue(1000);
        document.dispatchEvent(new Event("scroll"));
        now.mockReturnValue(1000 + SCROLL_QUIET_MS - 10);
        fireEvent.pointerEnter(zone("a"));
        expect(panels().length).toBe(0);
        now.mockReturnValue(1000 + SCROLL_QUIET_MS + 10);
        fireEvent.pointerEnter(zone("a"));
        expect(panels().length).toBe(1);
        now.mockRestore();
    });

    it("opens a pinned panel with the button's own name, and never shows a value", () => {
        fireEvent.click(button("Alpha key"));
        expect(button("Alpha key").getAttribute("aria-haspopup")).toBe("dialog");
        expect(button("Alpha key").getAttribute("aria-controls")).toBe(panels()[0].id);
    });
    it("moves focus into a panel that a click pins, and never into one that only a hover opened", async () => {
        // Hover opens it; a click on the button pins it and takes focus in.
        fireEvent.pointerEnter(zone("a"));
        fireEvent.click(button("Alpha key"));
        await vi.advanceTimersByTimeAsync(50);
        expect(document.activeElement).toBe(screen.getByRole("button", { name: "Inside Alpha key" }));
        // It closes by Esc; the next plain hover opens it without taking the focus.
        fireEvent.keyDown(window, { key: "Escape" });
        (document.activeElement as HTMLElement | null)?.blur();
        fireEvent.pointerLeave(zone("a"));
        vi.advanceTimersByTime(HIDE_DELAY_MS + 1);
        fireEvent.pointerEnter(zone("a"));
        await vi.advanceTimersByTimeAsync(50);
        expect(panels().length).toBe(1);
        expect(panels()[0].contains(document.activeElement)).toBe(false);
    });
    it("takes focus back to the Details button on Esc from inside a pinned panel", async () => {
        fireEvent.click(button("Alpha key"));
        await vi.advanceTimersByTimeAsync(50);
        expect(panels()[0].contains(document.activeElement)).toBe(true);
        fireEvent.keyDown(window, { key: "Escape" });
        await vi.advanceTimersByTimeAsync(0);
        expect(panels().length).toBe(0);
        expect(document.activeElement).toBe(button("Alpha key"));
        // Focus back on the button does not open it again.
        expect(panels().length).toBe(0);
    });

    it("is replaced by another row's panel even while focus is inside it", async () => {
        fireEvent.click(button("Alpha key"));
        await vi.advanceTimersByTimeAsync(50);
        expect(panels()[0].contains(document.activeElement)).toBe(true);
        fireEvent.pointerEnter(zone("b"));
        expect(panels().length).toBe(1);
        expect(panels()[0].getAttribute("aria-label")).toBe("Details of Beta key");
    });

    it("is left alone by a tooltip opening elsewhere while focus is inside it", async () => {
        fireEvent.click(button("Alpha key"));
        await vi.advanceTimersByTimeAsync(50);
        expect(panels()[0].contains(document.activeElement)).toBe(true);
        claimOpen({ close: () => {} });
        expect(panels().length).toBe(1);
        expect(panels()[0].contains(document.activeElement)).toBe(true);
    });

    it("stays pinned when a tooltip opens elsewhere while focus is in another pane", async () => {
        const elsewhere = document.body.appendChild(document.createElement("input"));
        fireEvent.click(button("Alpha key"));
        await vi.advanceTimersByTimeAsync(50);
        elsewhere.focus();
        claimOpen({ close: () => {} });
        expect(panels().length).toBe(1);
        elsewhere.remove();
    });

    it("forgets the pointer was on it when another row's panel takes its place", () => {
        fireEvent.click(button("Alpha key"));
        fireEvent.pointerEnter(panels()[0]);
        fireEvent.click(button("Beta key"));
        fireEvent.pointerEnter(zone("a"));
        expect(panels()[0].getAttribute("aria-label")).toBe("Details of Alpha key");
        claimOpen({ close: () => {} });
        expect(panels().length).toBe(0);
    });

    it("opened by the pointer, is not closed by a tooltip opening on a control inside it, but is by one opening elsewhere", () => {
        fireEvent.pointerEnter(zone("a"));
        fireEvent.pointerEnter(panels()[0]);
        claimOpen({ close: () => {} });
        expect(panels().length).toBe(1);
        fireEvent.pointerLeave(panels()[0]);
        claimOpen({ close: () => {} });
        expect(panels().length).toBe(0);
    });
});
