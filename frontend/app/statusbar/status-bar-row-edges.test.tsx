// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { render } from "solid-js/web";
import { describe, expect, it, vi } from "vitest";

import { markRowEdges, separatorsAtRowEdges, useRowEdges, type FlowItem } from "./status-bar-row-edges";

const readout = (row: number, width = 40): FlowItem => ({ centre: 11 + row * 22, width, separator: false });
const sep = (row: number, width = 6): FlowItem => ({ centre: 11 + row * 22, width, separator: true });

describe("separatorsAtRowEdges", () => {
    it("leaves separators between readouts of one row", () => {
        expect(separatorsAtRowEdges([readout(0), sep(0), readout(0), sep(0), readout(0)])).toEqual([false, false, false, false, false]);
    });

    it("marks a separator that ends a row, and one that starts the next", () => {
        // CPU | Mem |   <wrap>   | Net | R/W
        const items = [readout(0), sep(0), readout(0), sep(0), sep(1), readout(1), sep(1), readout(1)];
        expect(separatorsAtRowEdges(items)).toEqual([false, false, false, true, true, false, false, false]);
    });

    it("marks a separator alone at the start of a row, and one alone at the end of the last row", () => {
        expect(separatorsAtRowEdges([readout(0), sep(1), readout(1)])).toEqual([false, true, false]);
        expect(separatorsAtRowEdges([readout(0), readout(1), sep(1)])).toEqual([false, false, true]);
    });

    it("counts a run of separators as edges together", () => {
        expect(separatorsAtRowEdges([readout(0), sep(0), sep(0), readout(1)])).toEqual([false, true, true, false]);
    });

    it("ignores an item with no width (a hidden slot): it neither makes a row nor counts as a readout", () => {
        const hidden: FlowItem = { centre: 0, width: 0, separator: false };
        expect(separatorsAtRowEdges([readout(0), sep(0), hidden, readout(0)])).toEqual([false, false, false, false]);
        expect(separatorsAtRowEdges([readout(0), sep(0), { ...sep(0), width: 0 }, hidden])).toEqual([false, true, false, false]);
    });

    it("takes items whose centres differ by a pixel or two for one row", () => {
        const items = [readout(0), { ...sep(0), centre: 12.5 }, { ...readout(0), centre: 10 }];
        expect(separatorsAtRowEdges(items)).toEqual([false, false, false]);
    });
});

describe("markRowEdges", () => {
    const rect = (centre: number, width: number) => ({ top: centre - 10, height: 20, width }) as DOMRect;

    function bar(fit: string | null) {
        const el = document.createElement("div");
        el.className = "status-bar";
        if (fit) el.setAttribute("data-fit", fit);
        el.innerHTML = `<div class="status-bar-flow"><div class="status-bar-left" style="display: contents">
            <span id="a" class="status-bar-item">a</span>
            <span id="s1" class="stat-separator">|</span>
            <span id="b" class="status-bar-item">b</span>
            <span id="s2" class="stat-separator">|</span>
            <span id="c" class="status-bar-item">c</span></div></div>`;
        document.body.append(el);
        const at = (id: string, centre: number) => {
            const node = el.querySelector(`#${id}`) as HTMLElement;
            node.getBoundingClientRect = () => rect(centre, 30);
        };
        at("a", 11);
        at("s1", 11);
        at("b", 11);
        at("s2", 11);
        at("c", 33);
        return el;
    }

    it("marks the separator at the end of a row and leaves the one inside it", () => {
        const el = bar("rows");
        markRowEdges(el);
        expect(el.querySelector("#s1")!.hasAttribute("data-row-edge")).toBe(false);
        expect(el.querySelector("#s2")!.hasAttribute("data-row-edge")).toBe(true);
        el.remove();
    });

    it("unmarks when the bar goes back to one row", () => {
        const el = bar("rows");
        markRowEdges(el);
        el.removeAttribute("data-fit");
        markRowEdges(el);
        expect(el.querySelector("[data-row-edge]")).toBeNull();
        el.remove();
    });
});

describe("useRowEdges", () => {
    it("marks again when an item's own width changes, with the bar and its flow the size they were", async () => {
        const observed: Element[] = [];
        let notify: (() => void) | undefined;
        class FakeObserver {
            constructor(callback: () => void) {
                notify = callback;
            }
            observe(el: Element) {
                observed.push(el);
            }
            unobserve() {}
            disconnect() {}
        }
        const original = globalThis.ResizeObserver;
        globalThis.ResizeObserver = FakeObserver as unknown as typeof ResizeObserver;
        const frames: FrameRequestCallback[] = [];
        const raf = vi.spyOn(globalThis, "requestAnimationFrame").mockImplementation((cb) => frames.push(cb));
        try {
            const el = document.createElement("div");
            el.className = "status-bar";
            el.setAttribute("data-fit", "rows");
            el.innerHTML = `<div class="status-bar-flow" style="display: contents"><span id="a" class="status-bar-item">a</span><span id="s" class="stat-separator">|</span><span id="b" class="status-bar-item">b</span></div>`;
            document.body.append(el);
            const rows = { a: 11, s: 11, b: 11 };
            for (const id of ["a", "s", "b"] as const) {
                (el.querySelector(`#${id}`) as HTMLElement).getBoundingClientRect = () => ({ top: rows[id] - 10, height: 20, width: 30 }) as DOMRect;
            }
            const dispose = render(() => {
                useRowEdges(() => el);
                return null;
            }, document.createElement("div"));
            frames.shift()!(0); // the first marking: all on one row, so the separator stays
            expect(el.querySelector("#s")!.hasAttribute("data-row-edge")).toBe(false);
            expect(observed).toContain(el.querySelector("#a"));
            expect(observed).toContain(el.querySelector("#b"));
            rows.b = 33; // a width step wrapped "b": the separator now ends its row
            notify!();
            frames.shift()!(0);
            expect(el.querySelector("#s")!.hasAttribute("data-row-edge")).toBe(true);
            dispose();
            el.remove();
        } finally {
            raf.mockRestore();
            globalThis.ResizeObserver = original;
        }
    });
});
