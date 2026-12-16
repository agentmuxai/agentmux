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

    it("lets a ready-panel action row shrink and break at pane width", () => {
        mount(
            `<div class="move-in-ready"><div class="move-in-actions"><button>Undo but keep the agents</button><button>Cancel</button></div></div>`,
        );
        const button = getComputedStyle(document.querySelector(".move-in-actions button")!);
        expect(button.maxWidth).toBe("100%");
        expect(button.whiteSpace).toBe("normal");
        expect(button.overflowWrap).toBe("anywhere");
    });

    it("carries a failed agent in the error tone and breaks its long path", () => {
        mount(`<ul class="move-in-failures"><li>Finny: the folder /very/long/path/that/keeps/going/outside/the/pane was not made</li></ul>`);
        const line = getComputedStyle(document.querySelector(".move-in-failures li")!);
        expect(line.color).toBe("var(--error-text-color)");
        expect(line.overflowWrap).toBe("anywhere");
    });

    it("puts a domain's folder path on its own line and lets the name field shrink", () => {
        // #50115: a short folder path beside the Private flag read as one label, and at ~220px the name
        // field (a flex item with min-width: auto) held the panel open sideways.
        mount(
            `<div class="move-in-domain"><input class="move-in-domain-name"><span class="move-in-domain-flags"></span><span class="move-in-path">/work/site</span></div>`,
        );
        const path = getComputedStyle(document.querySelector(".move-in-domain .move-in-path")!);
        const name = getComputedStyle(document.querySelector(".move-in-domain-name")!);
        expect(path.flexBasis).toBe("100%");
        expect(name.minWidth).toMatch(/^0(px)?$/);
        expect(name.maxWidth).toBe("100%");
        // The Include/Private pair must be able to split in a ~220px pane: nowrap (the old rule) held the
        // panel open sideways and cut "Private" at the edge.
        const flags = getComputedStyle(document.querySelector(".move-in-domain-flags")!);
        expect(flags.flexWrap).toBe("wrap");
        expect(flags.whiteSpace).toBe("normal");
        expect(flags.minWidth).toMatch(/^0(px)?$/);
    });

    it("keeps the inventory table inside its wrapper at narrow widths and zoom", () => {
        // #50137: with every cell nowrap the table's min-content width held the pane open sideways on
        // macOS at 700px (worse at zoom 150%). The value cells wrap at their spaces, the tool cell breaks
        // anywhere, and the wrapper/panel may shrink below min-content, so containment does not depend on
        // one engine honouring overflow under a zoomed ancestor. Geometry is measured in
        // move-in-overflow.layout.test.ts where a browser exists; this runs everywhere.
        mount(
            `<div class="move-in"><div class="move-in-panel"><div class="move-in-table-wrap">` +
                `<table class="move-in-table"><tbody><tr><th scope="row">Tool</th><td>2026-12-04 – —</td></tr></tbody></table>` +
                `</div></div></div>`,
        );
        const panel = getComputedStyle(document.querySelector(".move-in-panel")!);
        const wrap = getComputedStyle(document.querySelector(".move-in-table-wrap")!);
        const cell = getComputedStyle(document.querySelector(".move-in-table td")!);
        const tool = getComputedStyle(document.querySelector(".move-in-table tbody th")!);
        expect(panel.minWidth).toMatch(/^0(px)?$/);
        expect(wrap.maxWidth).toBe("100%");
        expect(wrap.minWidth).toMatch(/^0(px)?$/);
        expect(wrap.overflowX).toBe("auto");
        expect(cell.whiteSpace).toBe("normal");
        expect(tool.overflowWrap).toBe("anywhere");
    });

    it("wraps the report's long inventory path instead of widening the pane", () => {
        mount(`<p class="move-in-muted move-in-report">Report: /Users/agentxx/.agentmux/agents/demoo/agentmux/.dev-home/00000/dev/default/0000000000000000/data/move-in/0000000000000-00000/inventory.json</p>`);
        const report = getComputedStyle(document.querySelector(".move-in-report")!);
        expect(report.overflowWrap).toBe("anywhere");
    });
});