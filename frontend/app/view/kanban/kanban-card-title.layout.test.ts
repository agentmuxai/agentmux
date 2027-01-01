// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A card's title, measured in a real browser (kanban-card.tsx, kanban.scss): the task number runs inline at the start
 * of the title, so the title wraps across the whole card and a later line starts at the card's left edge, under the
 * number. Compiles the real `kanban.scss`. It skips, rather than fails, on a machine with no usable browser
 * (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";

import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "kanban.scss")).css;

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#333;--main-bg-color:#222;
--font-sans:Arial,sans-serif;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--leading-tight:1.2;
--space-1:4px;--space-2:8px;--space-3:12px;--radius-full:999px;--radius-sm:3px;--duration-fast:0s;--duration-quick:0s}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}`;

const WIDTHS = [160, 200, 300, 420];
const LONG = "Fix: Kanban cards give the task number its own left column, so titles wrap into a narrow strip of the card";
const UNBROKEN = "Averyveryveryveryverylongwordwithnospacesatalltoseethatitstillwrapsinsidethecard";

/** Exactly the title markup of a card: the number and the age over the text. */
const title = (id: string, num: string, text: string) =>
    `<div class="kanban-card" id="${id}"><div class="kanban-card__title"><div class="kanban-card__top"><span class="kanban-card__num">${num}</span><span class="kanban-card__age">12m</span></div><span class="kanban-card__text">${text}</span></div></div>`;

const column = (w: number) =>
    `<div class="col" style="width:${w}px">${title(`long${w}`, "#49330", LONG)}${title(`word${w}`, "#49330", UNBROKEN)}${title(`short${w}`, "work#49330", "Short")}</div>`;

const MEASURE = `
const result = {};
for (const w of ${JSON.stringify(WIDTHS)}) {
  for (const k of ['long', 'word', 'short']) {
    const card = document.getElementById(k + w);
    const t = card.querySelector('.kanban-card__title').getBoundingClientRect();
    const num = card.querySelector('.kanban-card__num').getBoundingClientRect();
    const text = card.querySelector('.kanban-card__text');
    const range = document.createRange(); range.selectNodeContents(text);
    const rects = [...range.getClientRects()];
    result[k + w] = {
      cardWidth: card.getBoundingClientRect().width,
      titleLeft: t.left, titleRight: t.right, textHeight: text.getBoundingClientRect().height,
      numLeft: num.left, numRight: num.right, numHeight: num.height, numTop: num.top,
      textMinLeft: Math.min(...rects.map((r) => r.left)), textMaxRight: Math.max(...rects.map((r) => r.right)),
      scrollW: card.scrollWidth,
    };
  }
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    cardWidth: number;
    titleLeft: number;
    titleRight: number;
    textHeight: number;
    numLeft: number;
    numRight: number;
    numHeight: number;
    numTop: number;
    textMinLeft: number;
    textMaxRight: number;
    scrollW: number;
}

let m: Record<string, Measured> = {};
/** How many lines a title has, as its height against a one-line title's. */
const linesOf = (k: string) => Math.round(m[k].textHeight / m["short420"].textHeight);

if (BROWSER) beforeAll(async () => {
    m = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${WIDTHS.map(column).join("")}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 900, height: 1200 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("A card's title", () => {
    it("starts with the number, on the card's left edge", () => {
        for (const w of WIDTHS) expect(Math.abs(m[`long${w}`].numLeft - m[`long${w}`].titleLeft), `${w}px`).toBeLessThan(1);
    });

    it("wraps across the whole card: its lines start at the left edge, under the number", () => {
        for (const w of WIDTHS) {
            const c = m[`long${w}`];
            expect(linesOf(`long${w}`), `${w}px wraps`).toBeGreaterThan(1);
            expect(c.textMinLeft - c.titleLeft, `${w}px: a line of the text starts under the number`).toBeLessThan(2);
        }
    });

    it("uses the width the card gives it", () => {
        for (const w of WIDTHS) {
            const c = m[`long${w}`];
            expect(c.textMaxRight, `${w}px`).toBeLessThanOrEqual(c.titleRight + 1);
            // The widest line reaches to within a word of the right edge: no strip beside a column of its own.
            expect(c.titleRight - c.textMaxRight, `${w}px: the lines fill the card`).toBeLessThan(70);
        }
    });

    it("keeps the number whole, on one line, and the card no wider than its column", () => {
        for (const w of WIDTHS) {
            for (const k of ["long", "word", "short"]) {
                const c = m[`${k}${w}`];
                expect(c.numHeight, `${k} ${w}px: the number is one line`).toBeLessThan(20);
                expect(c.scrollW, `${k} ${w}px: nothing pushes the card wider`).toBeLessThanOrEqual(c.cardWidth + 1);
            }
        }
    });

    it("is cut after three lines", () => {
        for (const w of WIDTHS) expect(linesOf(`long${w}`), `${w}px`).toBeLessThanOrEqual(3);
        expect(linesOf("long160")).toBe(3);
    });

    it("takes no more lines than the text needs, even for one long word", () => {
        expect(linesOf("word160")).toBeGreaterThan(1);
        expect(linesOf("short420")).toBe(1);
        expect(linesOf("long420")).toBeLessThanOrEqual(linesOf("long160"));
    });
});
