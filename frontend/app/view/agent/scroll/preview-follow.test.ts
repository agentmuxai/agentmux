// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { createPreviewFollow } from "./preview-follow";

/** A scroller whose geometry reads are counted: each one is a layout when the page is dirty. */
function scroller(geo: { scrollTop: number; scrollHeight: number; clientHeight: number }) {
    const el = document.createElement("div");
    document.body.append(el);
    const reads = { n: 0 };
    for (const k of ["scrollTop", "scrollHeight", "clientHeight"] as const) {
        Object.defineProperty(el, k, {
            get: () => (reads.n++, geo[k]),
            set: (v: number) => {
                geo[k] = v;
            },
            configurable: true,
        });
    }
    return { el, reads, geo };
}

function preview(geo: { scrollTop: number; scrollHeight: number; clientHeight: number }, following = true) {
    const s = scroller(geo);
    const p = createPreviewFollow({ el: () => s.el, hidden: () => false, tag: () => "t1", following });
    p.attach(s.el);
    return { ...s, p };
}

describe("a scroll of a tool preview", () => {
    it("reads no geometry when nobody scrolled it", () => {
        const { p, reads } = preview({ scrollTop: 400, scrollHeight: 600, clientHeight: 200 });
        reads.n = 0;
        p.scrolled();
        p.scrolled();
        expect(reads.n).toBe(0);
        expect(p.following()).toBe(true);
    });

    it("still reads it, and still lets go of the bottom, when the person scrolls up", () => {
        const { p, el, reads, geo } = preview({ scrollTop: 400, scrollHeight: 600, clientHeight: 200 });
        p.resized(); // the reducer's last geometry: at the bottom
        el.dispatchEvent(new WheelEvent("wheel", { deltaY: -40, bubbles: true }));
        geo.scrollTop = 300;
        reads.n = 0;
        p.scrolled();
        expect(reads.n).toBeGreaterThan(0);
        expect(p.following()).toBe(false);
    });

    it("pins to the bottom when the output grows, as before", () => {
        const { p, geo } = preview({ scrollTop: 400, scrollHeight: 600, clientHeight: 200 });
        p.resized();
        geo.scrollHeight = 800;
        p.resized();
        expect(geo.scrollTop).toBe(800);
    });
});
