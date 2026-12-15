// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/**
 * #50225: the Move in summary's narrow-pane layout, checked against the real compiled stylesheet.
 * jsdom applies CSS rules but does no box layout, so this asserts the constraints a narrow split
 * pane at zoom 125% needs: a grid floor that can shrink below 240px, rows whose children may
 * shrink, and action buttons that wrap instead of holding the pane open. The geometry is
 * measured in move-in-summary.layout.test.ts where a browser exists; this runs everywhere.
 */

import { join } from "node:path";
import * as sass from "sass";
import { afterEach, beforeAll, describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "move-in.scss")).css;

beforeAll(() => {
    const style = document.createElement("style");
    style.textContent = css;
    document.head.appendChild(style);
});

afterEach(() => {
    document.body.innerHTML = "";
});

function mount(html: string): HTMLElement {
    document.body.innerHTML = html;
    return document.body;
}

describe("the Move in summary's narrow layout", () => {
    it("lets the panel be narrower than the old 240px grid floor", () => {
        mount(`<div class="move-in"><div class="move-in-summary"><div class="move-in-summary__grid"></div></div></div>`);
        const grid = getComputedStyle(document.querySelector(".move-in-summary__grid")!);
        // minmax(240px, 1fr) forced a track wider than a narrow split pane; min() keeps the
        // two-column feel without that floor.
        expect(grid.gridTemplateColumns).toContain("min(240px, 100%)");
        expect(grid.minWidth).toMatch(/^0(px)?$/);
        expect(getComputedStyle(document.querySelector(".move-in")!).minWidth).toMatch(/^0(px)?$/);
        expect(getComputedStyle(document.querySelector(".move-in-summary")!).minWidth).toMatch(/^0(px)?$/);
    });

    it("lets the summary's rows and their children shrink and wrap", () => {
        mount(
            `<div class="move-in-summary__row"><div class="move-in-summary__row-main"><span class="move-in-summary__strong">n</span></div>` +
                `<div class="move-in-actions"><button>Start an agent with a long name</button></div></div>`,
        );
        const row = getComputedStyle(document.querySelector(".move-in-summary__row")!);
        const main = getComputedStyle(document.querySelector(".move-in-summary__row-main")!);
        expect(row.flexWrap).toBe("wrap");
        expect(row.minWidth).toMatch(/^0(px)?$/);
        expect(main.minWidth).toMatch(/^0(px)?$/);
    });

    it("wraps a long action label instead of holding the pane open", () => {
        mount(
            `<div class="move-in-summary"><div class="move-in-actions"><button>Open the Move in board (2 cards)</button></div></div>`,
        );
        const button = getComputedStyle(document.querySelector(".move-in-summary .move-in-actions button")!);
        expect(button.whiteSpace).toBe("normal");
        expect(button.maxWidth).toBe("100%");
        expect(button.overflowWrap).toBe("anywhere");
    });

    it("wraps the report's long inventory path instead of widening the pane", () => {
        mount(`<p class="move-in-muted move-in-report">Report: /Users/alex/Library/Application Support/AgentMux/move-in/plan/inventory.json</p>`);
        const report = getComputedStyle(document.querySelector(".move-in-report")!);
        expect(report.overflowWrap).toBe("anywhere");
    });

    it("lets the Inventory table's scroll wrapper shrink inside its panel", () => {
        mount(`<div class="move-in-panel"><div class="move-in-table-wrap"><table class="move-in-table"></table></div></div>`);
        const wrap = getComputedStyle(document.querySelector(".move-in-table-wrap")!);
        // A block's min-width is its min-content size: without this the table's columns hold the panel open.
        expect(wrap.minWidth).toMatch(/^0(px)?$/);
        expect(wrap.overflowX).toBe("auto");
    });
});