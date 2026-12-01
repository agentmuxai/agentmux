// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { beforeEach, describe, expect, it } from "vitest";
import { measurePane } from "./zoom-fit-dom";

type Sizes = { sw?: number; cw?: number; sh?: number; ch?: number; rect?: [number, number, number, number]; offsetWidth?: number };

/** jsdom has no layout: give an element the sizes a browser would have measured. */
function size(el: Element, s: Sizes): void {
    const def = (k: string, v: number | undefined) => v !== undefined && Object.defineProperty(el, k, { configurable: true, value: v });
    def("scrollWidth", s.sw);
    def("clientWidth", s.cw);
    def("scrollHeight", s.sh);
    def("clientHeight", s.ch);
    def("offsetWidth", s.offsetWidth);
    if (s.rect) {
        const [l, t, r, b] = s.rect;
        (el as HTMLElement).getBoundingClientRect = () => ({ left: l, top: t, right: r, bottom: b, width: r - l, height: b - t, x: l, y: t, toJSON: () => ({}) }) as DOMRect;
    }
}

const opts = { axis: "x" as const, minTextPx: 8, view: "kanban" };
let root: HTMLElement;

beforeEach(() => {
    document.body.innerHTML = "";
    root = document.createElement("div");
    document.body.append(root);
});

describe("measurePane", () => {
    it("reports an ellipsis that cuts text, with what is visible and what it needs", () => {
        root.innerHTML = `<div id="t" style="text-overflow: ellipsis; overflow: hidden">Spec: MuxAPI zoom: an agent reads and sets pane</div>`;
        size(root.querySelector("#t")!, { sw: 342, cw: 210 });
        const m = measurePane(root, opts);
        expect(m.clipped).toEqual([{ label: "Spec: MuxAPI zoom: an agent reads and sets pane", kind: "ellipsis", visible_px: 210, needed_px: 342 }]);
    });

    it("ignores text that fits, and sub-pixel rounding", () => {
        root.innerHTML = `<div id="t" style="text-overflow: ellipsis; overflow: hidden">Short</div>`;
        size(root.querySelector("#t")!, { sw: 101, cw: 100 });
        expect(measurePane(root, opts).clipped).toEqual([]);
    });

    it("lists the columns of a sideways scroller that are out of its visible box, by heading", () => {
        root.innerHTML = `<div id="s" style="overflow-x: auto"><section id="a" aria-label="Backlog"></section><section id="b" aria-label="Done"></section></div>`;
        size(root.querySelector("#s")!, { sw: 400, cw: 300, rect: [0, 0, 300, 100] });
        size(root.querySelector("#a")!, { rect: [0, 0, 200, 100] });
        size(root.querySelector("#b")!, { rect: [200, 0, 400, 100] });
        const m = measurePane(root, opts);
        expect(m.out_of_view).toEqual([{ label: "Done", kind: "column", axis: "x", hidden_px: 100, hidden_fraction: 0.5 }]);
    });

    it("skips what is marked data-fit-ignore, and everything inside it", () => {
        root.innerHTML = `<div data-fit-ignore><div id="s" style="overflow-x: auto"><p id="t" style="text-overflow: ellipsis; overflow: hidden">cut</p></div></div>`;
        size(root.querySelector("#s")!, { sw: 400, cw: 300, rect: [0, 0, 300, 10] });
        size(root.querySelector("#t")!, { sw: 50, cw: 10 });
        const m = measurePane(root, opts);
        expect(m.clipped).toEqual([]);
        expect(m.out_of_view).toEqual([]);
    });

    it("never carries the text of a secret field: it is reported, if at all, as a hidden field", () => {
        root.innerHTML = `<div id="v" data-secret style="text-overflow: ellipsis; overflow: hidden">hunter2-the-password</div>`;
        size(root.querySelector("#v")!, { sw: 100, cw: 20 });
        const m = measurePane(root, opts);
        expect(JSON.stringify(m)).not.toContain("hunter2");
        expect(m.clipped.map((c) => c.label)).toEqual(["hidden field"]);
    });

    it("never carries the text of a secret field inside a labelled element", () => {
        root.innerHTML = `<div id="t" style="text-overflow: ellipsis; overflow: hidden">Token <span data-redact>hunter2-the-password</span><input type="password" value="x"><b aria-hidden="true">skipped</b> end</div>`;
        size(root.querySelector("#t")!, { sw: 300, cw: 50 });
        const m = measurePane(root, opts);
        expect(JSON.stringify(m)).not.toContain("hunter2");
        expect(m.clipped.map((c) => c.label)).toEqual(["Token end"]);
    });

    it("reports a wrapper that clips chips whose text is in child elements", () => {
        root.innerHTML = `<div id="row" style="overflow-x: hidden"><span class="chip">Working</span><span class="chip">3 files</span></div>`;
        size(root.querySelector("#row")!, { sw: 240, cw: 180 });
        expect(measurePane(root, opts).clipped).toEqual([{ label: "Working 3 files", kind: "clipped", visible_px: 180, needed_px: 240 }]);
    });

    it("does not report a clipping wrapper whose only text is a secret's", () => {
        root.innerHTML = `<div id="row" style="overflow-x: hidden"><span data-redact>hunter2</span></div>`;
        size(root.querySelector("#row")!, { sw: 240, cw: 180 });
        const m = measurePane(root, opts);
        expect(m.clipped).toEqual([]);
        expect(JSON.stringify(m)).not.toContain("hunter2");
    });

    it("reports text clipped at the bottom when the axis is y or both, not for x", () => {
        root.innerHTML = `<p id="note" style="overflow-y: hidden">A long note that runs to a third line</p>`;
        size(root.querySelector("#note")!, { sw: 100, cw: 100, sh: 60, ch: 40 });
        const cut = [{ label: "A long note that runs to a third line", kind: "clipped", axis: "y", visible_px: 40, needed_px: 60 }];
        expect(measurePane(root, { ...opts, axis: "y" }).clipped).toEqual(cut);
        expect(measurePane(root, { ...opts, axis: "both" }).clipped).toEqual(cut);
        expect(measurePane(root, opts).clipped).toEqual([]);
    });

    it("finds the smallest text as the viewer sees it and whether it is under the floor", () => {
        root.innerHTML = `<p id="a" style="font-size: 12px">Big</p><p id="b" style="font-size: 10px">In review</p>`;
        size(root.querySelector("#a")!, { offsetWidth: 100, rect: [0, 0, 83, 10] });
        size(root.querySelector("#b")!, { offsetWidth: 100, rect: [0, 0, 83, 10] });
        const m = measurePane(root, opts);
        expect(m.smallest_text).toEqual({ label: "In review", css_px: 10, effective_px: 8.3, below_floor: false });
        expect(measurePane(root, { ...opts, minTextPx: 9 }).smallest_text?.below_floor).toBe(true);
    });
});
