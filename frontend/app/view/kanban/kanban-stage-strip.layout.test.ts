// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The board's rows, measured in a real browser (kanban.scss, kanban-stage-strip.scss): in a tall pane the counted stage
 * strip is as tall as its words and the columns start right under it and take the rest, at a wide width and in the narrow
 * list; a board with no strip (a lane, or before the counts arrive) is laid out as before. Compiles the real style sheets.
 * It skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";

import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = [join(__dirname, "kanban.scss"), join(__dirname, "kanban-stage-strip.scss")].map((f) => sass.compile(f).css).join("\n");

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#333;--main-bg-color:#222;
--font-sans:Arial,sans-serif;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--text-xl:18px;--leading-tight:1.2;
--space-1:4px;--space-2:8px;--space-3:12px;--radius-full:999px;--radius-sm:3px;--duration-fast:0s;--duration-quick:0s;--ease-out:ease}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}
*{box-sizing:border-box}`;

const HEIGHT = 900;
const WIDE = 1400;
const NARROW = [460, 320];

/** A pane `width` px wide with a board of three short columns, with or without the stage strip. */
function pane(id: string, width: number, strip: boolean, cards = 1): string {
    const cell = (name: string) => `<span class="kanban-stage-strip__stage">${name} 1</span>`;
    const column = `<section class="kanban-column"><div class="kanban-column__head">Backlog</div><div class="kanban-column__list">${`<div class="kanban-card">task</div>`.repeat(cards)}</div></section>`;
    return `<div class="kanban-pane" style="width:${width}px;height:${HEIGHT}px"><div class="kanban-container"><div class="kanban" style="display:flex;flex-direction:column;height:100%"><div class="kanban-board" id="${id}">${
        strip ? `<div class="kanban-stage-strip">${cell("Backlog")}${cell("In progress")}${cell("Review")}</div>` : ""
    }${column.repeat(3)}</div></div></div></div>`;
}

const IDS = ["wide", "bare", "long", ...NARROW.map((w) => `narrow${w}`)];

const MEASURE = `
const result = {};
for (const id of ${JSON.stringify(IDS)}) {
  const board = document.getElementById(id), strip = board.querySelector('.kanban-stage-strip');
  const column = board.querySelector('.kanban-column').getBoundingClientRect(), box = board.getBoundingClientRect();
  result[id] = {
    boardHeight: box.height,
    columnHeight: column.height,
    above: strip ? column.top - strip.getBoundingClientRect().bottom : column.top - box.top,
    stripHeight: strip ? strip.getBoundingClientRect().height : 0,
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    boardHeight: number;
    columnHeight: number;
    above: number;
    stripHeight: number;
}

let measured: Record<string, Measured> = {};

if (BROWSER) beforeAll(async () => {
    const panes = pane("wide", WIDE, true) + pane("bare", WIDE, false) + pane("long", WIDE, true, 80) + NARROW.map((w) => pane(`narrow${w}`, w, true)).join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${panes}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 1600, height: 900 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("The board's stage strip in a tall pane", () => {
    it("is as tall as its words, with the columns right under it taking the rest of a wide pane", () => {
        const { above, stripHeight, columnHeight, boardHeight } = measured.wide;
        expect(above).toBeLessThanOrEqual(9);
        expect(stripHeight + above + columnHeight).toBeGreaterThanOrEqual(boardHeight - 2);
    });

    it("keeps a long column inside the board, so its cards scroll in the column", () => {
        const { above, stripHeight, columnHeight, boardHeight } = measured.long;
        expect(stripHeight + above + columnHeight).toBeLessThanOrEqual(boardHeight + 2);
    });

    it("leaves a board without a strip as it was: the columns take the whole height", () => {
        expect(measured.bare.above).toBeLessThanOrEqual(1);
        expect(measured.bare.columnHeight).toBeGreaterThanOrEqual(measured.bare.boardHeight - 2);
    });

    it("leaves the narrow list as it was: sections their own height, one under the other", () => {
        for (const w of NARROW) {
            const { above, columnHeight, boardHeight } = measured[`narrow${w}`];
            expect(above, `${w}px`).toBeLessThanOrEqual(9);
            expect(columnHeight, `${w}px`).toBeLessThan(boardHeight / 4);
        }
    });
});
