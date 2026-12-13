// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A popup over the Vault pane does not hold the wheel (vault-wheel.ts): the wheel over it scrolls the pane's one scroll behind it, in pixels, lines
 * or pages, and the popup itself is not scrolled. Made-up entries only.
 */
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/util/pointer-drag-state", () => ({ isPrimaryButtonDown: () => false }));

import { createDetailsCard, DetailsButton, DetailsPanel, newPanelId, resetPinnedCard, resetScrollGuard } from "./vault-details-card";
import { paneScroller, passWheelToPane } from "./vault-wheel";

/** A scroller whose scrollTop is kept, as jsdom does no layout. */
function scrollerWith(top = 0, height = 400): HTMLElement {
    const el = document.createElement("div");
    let value = top;
    Object.defineProperty(el, "scrollTop", { get: () => value, set: (v: number) => (value = v), configurable: true });
    Object.defineProperty(el, "clientHeight", { get: () => height, configurable: true });
    return el;
}

const wheel = (deltaY: number, deltaMode = 0) => new WheelEvent("wheel", { deltaY, deltaMode, cancelable: true, bubbles: true });

describe("passWheelToPane", () => {
    it("scrolls the pane by the wheel's own distance and takes the event", () => {
        const scroller = scrollerWith(10);
        const e = wheel(120);
        passWheelToPane(e, scroller);
        expect(scroller.scrollTop).toBe(130);
        expect(e.defaultPrevented).toBe(true);
    });

    it("reads a line as 16 pixels and a page as the pane's height", () => {
        const scroller = scrollerWith(0, 300);
        passWheelToPane(wheel(3, WheelEvent.DOM_DELTA_LINE), scroller);
        expect(scroller.scrollTop).toBe(48);
        passWheelToPane(wheel(1, WheelEvent.DOM_DELTA_PAGE), scroller);
        expect(scroller.scrollTop).toBe(348);
    });

    it("leaves a Ctrl or Cmd wheel alone: that is a zoom", () => {
        const scroller = scrollerWith(0);
        for (const mods of [{ ctrlKey: true }, { metaKey: true }]) {
            const e = new WheelEvent("wheel", { deltaY: 120, cancelable: true, ...mods });
            passWheelToPane(e, scroller);
            expect(e.defaultPrevented).toBe(false);
        }
        expect(scroller.scrollTop).toBe(0);
    });

    it("lets a panel that is taller than its room scroll itself, and passes the wheel on at its ends", () => {
        const scroller = scrollerWith(0);
        const panel = document.createElement("div");
        panel.style.overflowY = "auto";
        let top = 0;
        Object.defineProperty(panel, "scrollTop", { get: () => top, set: (v: number) => (top = v), configurable: true });
        Object.defineProperty(panel, "scrollHeight", { get: () => 500, configurable: true });
        Object.defineProperty(panel, "clientHeight", { get: () => 200, configurable: true });
        document.body.append(panel);
        const down = (): WheelEvent => {
            const e = wheel(60);
            Object.defineProperty(e, "target", { value: panel });
            return e;
        };
        const midway = down();
        passWheelToPane(midway, scroller, panel);
        expect(midway.defaultPrevented).toBe(false);
        expect(scroller.scrollTop).toBe(0);
        top = 300;
        const atEnd = down();
        passWheelToPane(atEnd, scroller, panel);
        expect(atEnd.defaultPrevented).toBe(true);
        expect(scroller.scrollTop).toBe(60);
        panel.remove();
    });

    it("does nothing without a pane to scroll", () => {
        const e = wheel(120);
        passWheelToPane(e, null);
        expect(e.defaultPrevented).toBe(false);
    });

    it("finds the pane's scroll container from inside it, and none from outside", () => {
        const pane = document.createElement("div");
        pane.className = "vault-scroll";
        const inner = document.createElement("span");
        pane.append(inner);
        expect(paneScroller(inner)).toBe(pane);
        expect(paneScroller(document.createElement("span"))).toBeNull();
        expect(paneScroller(null)).toBeNull();
    });
});

describe("the details panel over the pane", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        resetScrollGuard();
        resetPinnedCard();
    });
    afterEach(() => {
        cleanup();
        vi.useRealTimers();
    });

    it("scrolls the pane behind it when the wheel is over the panel", () => {
        function Row() {
            const card = createDetailsCard("w");
            const panelId = newPanelId();
            return (
                <div class="vault-scroll" data-testid="pane">
                    <span data-zone="w" onPointerEnter={card.zone.onPointerEnter} onPointerMove={card.zone.onPointerMove} onPointerLeave={card.zone.onPointerLeave}>
                        Alpha key
                    </span>
                    <DetailsButton label="Alpha key" card={card} panelId={panelId} />
                    <DetailsPanel label="Alpha key" card={card} panelId={panelId}>
                        <p>made-up details</p>
                    </DetailsPanel>
                </div>
            );
        }
        const { container } = render(() => <Row />);
        const pane = container.querySelector<HTMLElement>(".vault-scroll")!;
        let top = 0;
        Object.defineProperty(pane, "scrollTop", { get: () => top, set: (v: number) => (top = v), configurable: true });
        fireEvent.pointerEnter(container.querySelector("[data-zone='w']")!);
        const panel = document.querySelector<HTMLElement>('[role="dialog"]')!;
        expect(panel).toBeTruthy();
        const e = wheel(80);
        panel.dispatchEvent(e);
        expect(top).toBe(80);
        expect(e.defaultPrevented).toBe(true);
    });
});
