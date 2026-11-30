// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A latched element (the status bar): a value that changes length where the content just fits must not flip it between
// tiers; only a change of its width, a chrome zoom step, or a fresh `fitToWidth` takes it back.

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fitToWidth, useWidthFit } from "./width-fit";

class FakeObserver {
    static last: FakeObserver;
    constructor(public callback: (entries: { target: Element; contentRect?: { width: number } }[]) => void) {
        FakeObserver.last = this;
    }
    observe() {}
    unobserve() {}
    disconnect() {}
    /** A frame in which `target` was resized to `width` (the height may have changed too). */
    resized(target: Element, width?: number) {
        this.callback([{ target, contentRect: width === undefined ? undefined : { width } }]);
    }
}

const TIERS = ["rows", "shed"];

/** A bar whose content needs a width per tier, at a width the test sets, and which counts how often its tier is written. */
function bar() {
    const state = { width: 250, none: 300, rows: 200, shed: 100, writes: 0 };
    const el = document.createElement("div");
    const needAt = () => {
        const tier = el.getAttribute("data-fit");
        return tier === "rows" ? state.rows : tier === "shed" ? state.shed : state.none;
    };
    Object.defineProperty(el, "clientWidth", { get: () => state.width });
    Object.defineProperty(el, "scrollWidth", { get: () => Math.max(state.width, needAt()) });
    const set = el.setAttribute.bind(el);
    el.setAttribute = (k: string, v: string) => {
        if (el.getAttribute(k) !== v) state.writes++;
        set(k, v);
    };
    const remove = el.removeAttribute.bind(el);
    el.removeAttribute = (k: string) => {
        if (el.hasAttribute(k)) state.writes++;
        remove(k);
    };
    document.body.append(el);
    return { el, state };
}

beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("ResizeObserver", FakeObserver);
});
afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    vi.useRealTimers();
});

function mounted(latch: boolean) {
    const part = document.createElement("span");
    const b = bar();
    render(() => {
        useWidthFit(() => b.el, TIERS, () => [part], undefined, undefined, latch);
        return null;
    });
    FakeObserver.last.resized(b.el, b.state.width);
    return { ...b, part, observer: FakeObserver.last };
}

describe("a latched element", () => {
    it("goes to the next tier when its content is too long, and stays there when the value is short again", () => {
        const { el, state, part, observer } = mounted(true);
        expect(el.getAttribute("data-fit")).toBe("rows");
        state.none = 240; // the value is shorter: one row would fit now
        observer.resized(part);
        expect(el.getAttribute("data-fit")).toBe("rows");
    });

    it("does not flip while a value changes length every second at the border, and writes nothing after the first fit", () => {
        const { el, state, part, observer } = mounted(true);
        const written = state.writes;
        for (let i = 0; i < 20; i++) {
            state.none = i % 2 ? 240 : 260;
            observer.resized(part);
            vi.advanceTimersByTime(1000);
            expect(el.getAttribute("data-fit")).toBe("rows");
        }
        expect(state.writes).toBe(written);
    });

    it("an element that is not latched does flip, which is what the latch is for", () => {
        const { el, state, part, observer } = mounted(false);
        expect(el.getAttribute("data-fit")).toBe("rows");
        state.none = 240;
        observer.resized(part);
        expect(el.hasAttribute("data-fit")).toBe(false);
    });

    it("goes up again when a value grows past what the tier it is on holds, and stays up", () => {
        const { el, state, part, observer } = mounted(true);
        state.rows = 260;
        observer.resized(part);
        expect(el.getAttribute("data-fit")).toBe("shed");
        state.rows = 200;
        observer.resized(part);
        expect(el.getAttribute("data-fit")).toBe("shed");
    });

    it("comes back only after a width change that makes room, once the resizing has stopped", () => {
        const { el, state, observer } = mounted(true);
        state.none = 240;
        state.width = 260; // 20 px wider: room for the 240 px the content needs now
        observer.resized(el, 260);
        vi.advanceTimersByTime(300);
        expect(el.hasAttribute("data-fit")).toBe(false);
    });

    it("stays on a second tier when the width changes but makes no room", () => {
        const { el, state, observer } = mounted(true);
        state.width = 230;
        observer.resized(el, 230);
        vi.advanceTimersByTime(300);
        expect(el.getAttribute("data-fit")).toBe("rows");
    });

    it("takes a change of height alone, the new row, for no resize: it stays when the value is short", () => {
        const { el, state, part, observer } = mounted(true);
        state.none = 240;
        observer.resized(el, 250); // the same width, taller by a row
        observer.resized(part);
        vi.advanceTimersByTime(1000);
        expect(el.getAttribute("data-fit")).toBe("rows");
    });

    it("comes back at a chrome zoom step", () => {
        const frames: (() => void)[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: () => void) => frames.push(cb));
        vi.stubGlobal("cancelAnimationFrame", () => {});
        const b = bar();
        const [zoom, setZoom] = createSignal(1);
        render(() => {
            useWidthFit(() => b.el, TIERS, () => [], zoom, undefined, true);
            return null;
        });
        FakeObserver.last.resized(b.el, 250);
        expect(b.el.getAttribute("data-fit")).toBe("rows");
        b.state.none = 240;
        setZoom(0.9);
        frames.splice(0).forEach((cb) => cb());
        expect(b.el.hasAttribute("data-fit")).toBe(false);
    });

    it("comes back when it is fitted afresh, as when an item that came and went leaves it", () => {
        const { el, state } = mounted(true);
        state.none = 240;
        fitToWidth(el, TIERS, undefined, true);
        expect(el.hasAttribute("data-fit")).toBe(false);
    });
});
