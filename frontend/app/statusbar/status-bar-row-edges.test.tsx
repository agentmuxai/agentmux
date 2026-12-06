// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { markRowEdges, separatorsAtRowEdges, type FlowItem } from "./status-bar-row-edges";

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
