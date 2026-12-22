// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";
import { visibleRect, type CssBox } from "./pane-visible-rect";

/** jsdom does not expand the `overflow` shorthand into the axes the code reads. */
const HIDDEN = { overflowX: "hidden", overflowY: "hidden" } as const;
const WIN = { innerWidth: 1000, innerHeight: 800 };

/** An element whose rect is `box`, with inline style. */
function el(box: CssBox, style: Partial<CSSStyleDeclaration> = {}, parent: Element = document.body): HTMLDivElement {
    const d = document.createElement("div");
    Object.assign(d.style, style);
    d.getBoundingClientRect = () =>
        ({ x: box.x, y: box.y, left: box.x, top: box.y, width: box.width, height: box.height, right: box.x + box.width, bottom: box.y + box.height }) as DOMRect;
    parent.appendChild(d);
    return d;
}

afterEach(() => {
    document.body.innerHTML = "";
});

describe("visibleRect: the page is never drawn outside what the pane shows", () => {
    it("keeps a placeholder that is fully inside the window and its frames", () => {
        const frame = el({ x: 0, y: 0, width: 600, height: 400 }, HIDDEN);
        const ph = el({ x: 10, y: 20, width: 300, height: 200 }, {}, frame);
        expect(visibleRect(ph, { x: 10, y: 20, width: 300, height: 200 }, WIN)).toEqual({ rect: { x: 10, y: 20, width: 300, height: 200 }, cut: null });
    });

    it("cuts a placeholder wider than a clipping frame to the frame", () => {
        const frame = el({ x: 100, y: 50, width: 300, height: 200 }, HIDDEN);
        const ph = el({ x: 100, y: 50, width: 500, height: 400 }, {}, frame);
        expect(visibleRect(ph, { x: 100, y: 50, width: 500, height: 400 }, WIN)).toEqual({ rect: { x: 100, y: 50, width: 300, height: 200 }, cut: "ancestor" });
    });

    it("cuts only on the axis the ancestor clips", () => {
        const frame = el({ x: 0, y: 0, width: 300, height: 200 }, { overflowX: "hidden", overflowY: "visible" });
        const ph = el({ x: 0, y: 0, width: 500, height: 400 }, {}, frame);
        expect(visibleRect(ph, { x: 0, y: 0, width: 500, height: 400 }, WIN).rect).toEqual({ x: 0, y: 0, width: 300, height: 400 });
    });

    it("cuts to the padding box, inside the ancestor's border", () => {
        const frame = el({ x: 0, y: 0, width: 300, height: 200 }, { ...HIDDEN, borderLeftWidth: "4px", borderTopWidth: "4px", borderRightWidth: "4px", borderBottomWidth: "4px" });
        const ph = el({ x: 0, y: 0, width: 500, height: 400 }, {}, frame);
        expect(visibleRect(ph, { x: 0, y: 0, width: 500, height: 400 }, WIN).rect).toEqual({ x: 4, y: 4, width: 292, height: 192 });
    });

    it("cuts at every clipping ancestor, nearest first", () => {
        const outer = el({ x: 0, y: 0, width: 400, height: 300 }, HIDDEN);
        const inner = el({ x: 50, y: 50, width: 600, height: 600 }, { overflowX: "auto", overflowY: "auto" }, outer);
        const ph = el({ x: 50, y: 50, width: 600, height: 600 }, {}, inner);
        expect(visibleRect(ph, { x: 50, y: 50, width: 600, height: 600 }, WIN).rect).toEqual({ x: 50, y: 50, width: 350, height: 250 });
    });

    it("cuts to the window when the placeholder runs past its edge", () => {
        const ph = el({ x: 800, y: 700, width: 400, height: 300 });
        expect(visibleRect(ph, { x: 800, y: 700, width: 400, height: 300 }, WIN)).toEqual({ rect: { x: 800, y: 700, width: 200, height: 100 }, cut: "window" });
        const left = el({ x: -50, y: -20, width: 200, height: 100 });
        expect(visibleRect(left, { x: -50, y: -20, width: 200, height: 100 }, WIN).rect).toEqual({ x: 0, y: 0, width: 150, height: 80 });
    });

    it("is empty when nothing of the placeholder shows", () => {
        const frame = el({ x: 0, y: 0, width: 100, height: 100 }, HIDDEN);
        const ph = el({ x: 300, y: 300, width: 200, height: 200 }, {}, frame);
        const out = visibleRect(ph, { x: 300, y: 300, width: 200, height: 200 }, WIN);
        expect(out.rect).toEqual({ x: 0, y: 0, width: 0, height: 0 });
        expect(out.cut).toBe("ancestor");
        const outside = el({ x: 2000, y: 0, width: 100, height: 100 });
        expect(visibleRect(outside, { x: 2000, y: 0, width: 100, height: 100 }, WIN).rect.width).toBe(0);
    });

    it("leaves an absolutely positioned placeholder out of the frames below its containing block", () => {
        const containing = el({ x: 0, y: 0, width: 900, height: 700 }, { position: "relative" });
        const frame = el({ x: 0, y: 0, width: 100, height: 100 }, HIDDEN, containing);
        const ph = el({ x: 0, y: 0, width: 500, height: 400 }, { position: "absolute" }, frame);
        expect(visibleRect(ph, { x: 0, y: 0, width: 500, height: 400 }, WIN).rect).toEqual({ x: 0, y: 0, width: 500, height: 400 });
    });

    it("still cuts an absolutely positioned placeholder at its containing block", () => {
        const containing = el({ x: 0, y: 0, width: 300, height: 200 }, { position: "relative", ...HIDDEN });
        const ph = el({ x: 0, y: 0, width: 500, height: 400 }, { position: "absolute" }, containing);
        expect(visibleRect(ph, { x: 0, y: 0, width: 500, height: 400 }, WIN).rect).toEqual({ x: 0, y: 0, width: 300, height: 200 });
    });

    it("cuts a fixed placeholder to the window alone", () => {
        const frame = el({ x: 0, y: 0, width: 100, height: 100 }, HIDDEN);
        const ph = el({ x: 0, y: 0, width: 500, height: 400 }, { position: "fixed" }, frame);
        expect(visibleRect(ph, { x: 0, y: 0, width: 500, height: 400 }, WIN).rect).toEqual({ x: 0, y: 0, width: 500, height: 400 });
    });
});
