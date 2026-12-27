// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", () => ({ getSettingsKeyAtom: () => () => undefined }));
import { attachScrollHandoff } from "./scroll-handoff";
import { canMove, hasRoom, planPanelWheel } from "./panel-wheel";

interface Geo {
    top: number;
    left: number;
    room: number;
    roomX: number;
}

/** A part with stubbed geometry: `room` pixels to scroll down, `roomX` sideways. 0 means it fits. */
function part(overflow: string, g: Partial<Geo> = {}): { el: HTMLElement; g: Geo } {
    const geo: Geo = { top: 0, left: 0, room: 0, roomX: 0, ...g };
    const el = document.createElement("div");
    el.style.setProperty("overflow-y", overflow);
    el.style.setProperty("overflow-x", overflow);
    const define = (name: string, get: () => number, set?: (v: number) => void) =>
        Object.defineProperty(el, name, { configurable: true, get, set });
    define("clientHeight", () => 200);
    define("scrollHeight", () => 200 + geo.room);
    define("clientWidth", () => 300);
    define("scrollWidth", () => 300 + geo.roomX);
    define("scrollTop", () => geo.top, (v) => (geo.top = Math.max(0, Math.min(geo.room, v))));
    define("scrollLeft", () => geo.left, (v) => (geo.left = Math.max(0, Math.min(geo.roomX, v))));
    return { el, g: geo };
}

/** The transcript with a row, and the hover panel at the document body (outside it), as `PeekOverlay` renders it. */
function setup(panelGeo: Partial<Geo> = {}, overflow = "auto") {
    const pane = document.createElement("div");
    pane.className = "agent-document";
    let paneTop = 1000;
    Object.defineProperty(pane, "scrollTop", { configurable: true, get: () => paneTop, set: (v) => (paneTop = v) });
    const row = document.createElement("div");
    pane.appendChild(row);
    document.body.appendChild(pane);
    const panel = part(overflow, panelGeo);
    document.body.appendChild(panel.el);
    const detach = attachScrollHandoff(panel.el, { pane: () => row.closest<HTMLElement>(".agent-document"), keepWheel: true });
    /** One wheel event; true when the page's own scrolling was cancelled. */
    const wheel = (target: Element, init: WheelEventInit = { deltaY: 120 }) => {
        const e = new WheelEvent("wheel", { bubbles: true, cancelable: true, ...init });
        target.dispatchEvent(e);
        return e.defaultPrevented;
    };
    return { pane: () => paneTop, panel, wheel, detach };
}

/** A log inside the panel, the part that scrolls when the panel itself fits. */
function withLog(s: ReturnType<typeof setup>, g: Partial<Geo>, overflow = "auto") {
    const log = part(overflow, g);
    s.panel.el.appendChild(log.el);
    const text = document.createElement("span");
    log.el.appendChild(text);
    const header = document.createElement("div");
    s.panel.el.insertBefore(header, log.el);
    return { log, text, header };
}

afterEach(() => {
    document.body.innerHTML = "";
});

describe("the wheel over the hover panel keeps to the panel when it can scroll", () => {
    it("a panel that scrolls, mid-way: the browser scrolls it, the transcript stays", () => {
        const s = setup({ room: 400, top: 100 });
        expect(s.wheel(s.panel.el, { deltaY: 120 })).toBe(false);
        expect(s.wheel(s.panel.el, { deltaY: -120 })).toBe(false);
        expect(s.pane()).toBe(1000);
    });

    it("at the bottom end the wheel does nothing: no skid, no hand-off, every notch after it", () => {
        const s = setup({ room: 400, top: 400 });
        for (let i = 0; i < 6; i++) expect(s.wheel(s.panel.el, { deltaY: 120 })).toBe(true);
        expect(s.pane()).toBe(1000);
    });

    it("at the top end the wheel does nothing", () => {
        const s = setup({ room: 400, top: 0 });
        for (let i = 0; i < 6; i++) expect(s.wheel(s.panel.el, { deltaY: -120 })).toBe(true);
        expect(s.pane()).toBe(1000);
    });

    it("a trackpad's momentum past the end is held event by event", () => {
        const s = setup({ room: 400, top: 399.5 });
        const results = [40, 30, 22, 15, 9, 4, 2, 1].map((deltaY) => s.wheel(s.panel.el, { deltaY }));
        expect(results.slice(1).every(Boolean)).toBe(true);
        expect(s.pane()).toBe(1000);
    });

    it("a panel with nothing to scroll still hands every notch to the transcript", () => {
        const s = setup({ room: 0 });
        expect(s.wheel(s.panel.el, { deltaY: 120 })).toBe(true);
        expect(s.pane()).toBe(1120);
        expect(s.wheel(s.panel.el, { deltaY: -120 })).toBe(true);
        expect(s.pane()).toBe(1000);
    });

    it("a part inside a panel that fits scrolls natively mid-way, and holds at its ends", () => {
        const s = setup({ room: 0 });
        const { log, text } = withLog(s, { room: 300, top: 100 });
        expect(s.wheel(text, { deltaY: 120 })).toBe(false);
        log.g.top = 300;
        expect(s.wheel(text, { deltaY: 120 })).toBe(true);
        log.g.top = 0;
        expect(s.wheel(text, { deltaY: -120 })).toBe(true);
        expect(s.pane()).toBe(1000);
    });

    it("a nested block at its end hands the wheel to the part around it, inside the panel, never past it", () => {
        const s = setup({ room: 500, top: 50 });
        const { log, text } = withLog(s, { room: 300, top: 300 });
        expect(s.wheel(text, { deltaY: 120 })).toBe(true);
        expect(s.panel.g.top).toBe(170);
        expect(log.g.top).toBe(300);
        s.panel.g.top = 500;
        expect(s.wheel(text, { deltaY: 120 })).toBe(true);
        expect(s.panel.g.top).toBe(500);
        expect(s.pane()).toBe(1000);
    });

    it("the wheel over the panel's header scrolls the part that can, and the transcript stays", () => {
        const s = setup({ room: 0 });
        const { log, header } = withLog(s, { room: 300, top: 0 });
        expect(s.wheel(header, { deltaY: 120 })).toBe(true);
        expect(log.g.top).toBe(120);
        expect(s.pane()).toBe(1000);
        log.g.top = 300;
        expect(s.wheel(header, { deltaY: 120 })).toBe(true);
        expect(log.g.top).toBe(300);
        expect(s.pane()).toBe(1000);
    });

    it("a wheel in lines moves a part by hand by lines, not pixels", () => {
        const s = setup({ room: 0 });
        const { log, header } = withLog(s, { room: 600, top: 0 });
        s.wheel(header, { deltaY: 3, deltaMode: 1 });
        expect(log.g.top).toBe(120);
    });

    it("a sideways wheel over a wide command scrolls it, and holds at its ends", () => {
        const s = setup({ room: 0, roomX: 0 });
        const { log, text } = withLog(s, { room: 0, roomX: 500, left: 100 });
        expect(s.wheel(text, { deltaX: 120, deltaY: 0 })).toBe(false);
        log.g.left = 500;
        expect(s.wheel(text, { deltaX: 120, deltaY: 0 })).toBe(true);
        log.g.left = 0;
        expect(s.wheel(text, { deltaX: -120, deltaY: 0 })).toBe(true);
        expect(s.pane()).toBe(1000);
    });

    it("shift+wheel over a wide command goes sideways the same way", () => {
        const s = setup({ room: 0, roomX: 0 });
        const { log, text } = withLog(s, { room: 0, roomX: 500, left: 500 });
        expect(s.wheel(text, { deltaY: 120, shiftKey: true })).toBe(true);
        expect(s.pane()).toBe(1000);
        log.g.left = 100;
        expect(s.wheel(text, { deltaY: 120, shiftKey: true })).toBe(false);
    });

    it("a sideways wheel over a panel with no sideways scroll does nothing to the transcript", () => {
        const s = setup({ room: 0 });
        expect(s.wheel(s.panel.el, { deltaX: 120, deltaY: 0 })).toBe(false);
        expect(s.pane()).toBe(1000);
    });

    it("ctrl+wheel is the pane's zoom: left alone", () => {
        const s = setup({ room: 400, top: 400 });
        expect(s.wheel(s.panel.el, { deltaY: 120, ctrlKey: true })).toBe(false);
        expect(s.pane()).toBe(1000);
    });

    it("a box that does not ask for it still skids and hands on at its edge, as before", () => {
        const s = setup({ room: 400, top: 400 });
        s.detach();
        const detach = attachScrollHandoff(s.panel.el, { pane: () => document.querySelector<HTMLElement>(".agent-document") });
        expect(s.wheel(s.panel.el, { deltaY: 120 })).toBe(true);
        expect(s.pane()).toBe(1120);
        detach();
    });

    describe("edge cases and boundary conditions", () => {
        it("hasRoom requires room to strictly exceed SLACK (1px)", () => {
            const { el: elSlack } = part("auto", { room: 1 });
            expect(hasRoom(elSlack, "y")).toBe(false);

            const { el: elMore } = part("auto", { room: 2 });
            expect(hasRoom(elMore, "y")).toBe(true);
        });

        it("scrolls recognizes scroll and overlay overflow modes, but rejects hidden and visible", () => {
            const root = document.createElement("div");

            // overflow: scroll
            const { el: elScroll } = part("scroll", { room: 100 });
            root.appendChild(elScroll);
            const planScroll = planPanelWheel(root, elScroll, { deltaX: 0, deltaY: 10, deltaMode: 0, shiftKey: false });
            expect(planScroll).toEqual({ kind: "native" });

            // overflow: overlay
            const { el: elOverlay } = part("overlay", { room: 100 });
            root.appendChild(elOverlay);
            const planOverlay = planPanelWheel(root, elOverlay, { deltaX: 0, deltaY: 10, deltaMode: 0, shiftKey: false });
            expect(planOverlay).toEqual({ kind: "native" });

            // overflow: hidden
            const { el: elHidden } = part("hidden", { room: 100 });
            root.appendChild(elHidden);
            const planHidden = planPanelWheel(elHidden, elHidden, { deltaX: 0, deltaY: 10, deltaMode: 0, shiftKey: false });
            expect(planHidden).toBeNull();

            // overflow: visible
            const { el: elVisible } = part("visible", { room: 100 });
            root.appendChild(elVisible);
            const planVisible = planPanelWheel(elVisible, elVisible, { deltaX: 0, deltaY: 10, deltaMode: 0, shiftKey: false });
            expect(planVisible).toBeNull();
        });

        it("scrolls checks the specific axis overflow (overflowX vs overflowY)", () => {
            const { el } = part("visible", { room: 100, roomX: 100 });
            el.style.setProperty("overflow-x", "scroll");
            el.style.setProperty("overflow-y", "hidden");

            // Horizontal wheel works
            const planX = planPanelWheel(el, el, { deltaX: 50, deltaY: 0, deltaMode: 0, shiftKey: false });
            expect(planX).toEqual({ kind: "native" });

            // Vertical wheel fails because overflowY is hidden
            const planY = planPanelWheel(el, el, { deltaX: 0, deltaY: 50, deltaMode: 0, shiftKey: false });
            expect(planY).toBeNull();
        });

        it("canMove accurately enforces SLACK at the far boundary and zero at the near boundary", () => {
            const { el } = part("auto", { room: 100, top: 99 });
            // at = 99, room = 100: at + SLACK = 100, which is not strictly < room (100)
            expect(canMove(el, "y", 1)).toBe(false);

            // at = 98: at + SLACK = 99 < 100
            el.scrollTop = 98;
            expect(canMove(el, "y", 1)).toBe(true);

            // at = 0: top boundary
            el.scrollTop = 0;
            expect(canMove(el, "y", -1)).toBe(false);

            // at = 1: can move up
            el.scrollTop = 1;
            expect(canMove(el, "y", -1)).toBe(true);

            // test dir <= 0 edge case where dir is 0
            el.scrollTop = 99;
            expect(canMove(el, "y", 0 as any)).toBe(false);
        });

        it("wheelOf chooses vertical axis when |deltaX| === |deltaY|", () => {
            const { el } = part("auto", { room: 100, roomX: 100 });
            // |deltaX| === |deltaY| === 60 -> should pick vertical axis "y"
            const plan = planPanelWheel(el, el, { deltaX: 60, deltaY: 60, deltaMode: 0, shiftKey: false });
            expect(plan).toEqual({ kind: "native" });

            // Verify by making vertical boundary blocked: if it picks y, it should hold
            el.scrollTop = 100;
            const planHold = planPanelWheel(el, el, { deltaX: 60, deltaY: 60, deltaMode: 0, shiftKey: false });
            expect(planHold).toEqual({ kind: "hold" });
        });

        it("planPanelWheel ignores targets that are outside root and stops before traversing ancestors outside root", () => {
            const root = document.createElement("div");
            const outsideTarget = document.createElement("div");
            outsideTarget.style.setProperty("overflow-y", "scroll");

            const plan = planPanelWheel(root, outsideTarget, { deltaX: 0, deltaY: 50, deltaMode: 0, shiftKey: false });
            expect(plan).toBeNull();

            // Ancestor outside root has scroll room, but target is inside root with no room
            const { el: ancestor } = part("scroll", { room: 500 });
            const target = document.createElement("div");
            ancestor.appendChild(root);
            root.appendChild(target);

            const plan2 = planPanelWheel(root, target, { deltaX: 0, deltaY: 50, deltaMode: 0, shiftKey: false });
            expect(plan2).toBeNull();
        });

        it("computes page mode (deltaMode 2) by multiplying delta by clientHeight for y and clientWidth for x", () => {
            const root = document.createElement("div");
            const { el } = part("auto", { room: 1000, roomX: 1000 });
            const header = document.createElement("div");
            root.appendChild(header);
            root.appendChild(el);

            // Over header (not el), so planPanelWheel produces { kind: "move", by: ... }
            // Vertical: clientHeight is 200, delta = 2 pages -> by = 400
            const planY = planPanelWheel(root, header, { deltaX: 0, deltaY: 2, deltaMode: 2, shiftKey: false });
            expect(planY).toEqual({
                kind: "move",
                el,
                axis: "y",
                by: 400,
            });

            // Horizontal: clientWidth is 300, delta = 3 pages -> by = 900
            const planX = planPanelWheel(root, header, { deltaX: 3, deltaY: 0, deltaMode: 2, shiftKey: false });
            expect(planX).toEqual({
                kind: "move",
                el,
                axis: "x",
                by: 900,
            });
        });

        it("returns null when wheel deltaX and deltaY are both 0", () => {
            const { el } = part("auto", { room: 100 });
            const plan = planPanelWheel(el, el, { deltaX: 0, deltaY: 0, deltaMode: 0, shiftKey: false });
            expect(plan).toBeNull();
        });
    });
});
