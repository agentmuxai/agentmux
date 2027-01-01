// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The narrow Kanban's bar of section links, measured in a real browser (kanban-section-bar.tsx): it stays at the top of the
 * list while the list scrolls, wraps to more lines when its links do not fit, never scrolls the list sideways, and the
 * sections' own sticky heads sit under it, not behind it. The stage strip above the bar is measured the same way:
 * a phrase wraps between words, and a short word stays whole. Compiles the real `kanban.scss`, the bar's styles, the
 * strip's styles and the shared coloured section. The bar's height is put in `--kanban-bar-h` the way the component does. It skips, rather than fails, on
 * a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";
import { stageNameBreaks, stageStripNameBreaks } from "./kanban-stage-name";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = [join(__dirname, "kanban.scss"), join(__dirname, "kanban-section-bar.scss"), join(__dirname, "kanban-stage-strip.scss")]
    .map((f) => sass.compile(f).css)
    .join("\n");

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#333;--main-bg-color:#222;
--font-sans:Arial,sans-serif;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--text-xl:18px;--text-2xl:20px;--leading-tight:1.2;
--space-1:4px;--space-2:8px;--space-3:12px;--radius-full:999px;--radius-sm:3px;--z-tab-name:3;--kanban-stage:#4a90d9;
--duration-quick:0s}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}.pane{margin:6px 0}
.kanban-board>.kanban-stage-strip{display:flex!important}
.ui-button{display:inline-flex;box-sizing:border-box;white-space:nowrap;min-height:28px;padding:4px 8px}
.kanban-column__label i{display:inline-block;width:0.75em;height:0.75em}`;

// The bar hides the strip; it is measured here as a list without the bar shows it (the override above).
const NAMES = ["Needs you", "Backlog", "In Research", "Spec'd", "In progress", "Review", "Merged", "Released"];

/** The `--break` class the components add when a stage word is too long to stay whole. */
function breakClass(base: string, name: string): string {
    return stageNameBreaks(name) ? `${base} ${base}--break` : base;
}

/** One stage cell per name, the way the strip renders them: name, then count. The strip name carries the break class only for a word longer than any built-in stage word. */
function strip(names: string[]): string {
    const cells = names.map((n, i) => {
        const arrow = i > 0 ? `<span class="kanban-stage-strip__arrow">→</span>` : "";
        const nameClass = stageStripNameBreaks(n) ? "kanban-stage-strip__name kanban-stage-strip__name--break" : "kanban-stage-strip__name";
        return (
            `${arrow}<button type="button" class="ui-button kanban-stage-strip__stage">` +
            `<span class="${nameClass}">${n}</span>` +
            `<span class="kanban-stage-strip__count">${i + 3}</span></button>`
        );
    }).join("");
    return `<div class="kanban-stage-strip">${cells}</div>`;
}

/** A narrow list `width` px wide: the strip, the bar, then one section per name, each tall enough to scroll the list. */
function pane(id: string, width: number, zoom: number, names: string[] = NAMES, stripNames?: string[]): string {
    const links = names.map(
        (n, i) =>
            `<a class="kanban-section-bar__link" href="#s${i}"><span class="${breakClass("kanban-section-bar__name", n)}">${n}</span><span class="kanban-section-bar__count">${i + 3}</span></a>`
    ).join("");
    const sections = names.map(
        (n, i) =>
            `<section class="kanban-column" data-stage-id="s${i}"><div class="kanban-column__head"><span class="${breakClass("kanban-column__label", n)}"><i class="fa-solid fa-chevron-down" aria-hidden="true"></i>${n}</span><span class="kanban-column__count">${i + 3}</span></div>` +
            `<div class="kanban-column__list"><div style="height:140px">cards</div></div></section>`
    ).join("");
    return (
        `<div class="pane" style="zoom:${zoom}"><div class="kanban-container" id="${id}" style="width:${width / zoom}px;height:${360 / zoom}px">` +
        `<div class="kanban" style="display:flex;flex-direction:column;height:100%"><div class="kanban-board">` +
        `${stripNames ? strip(stripNames) : ""}` +
        `<nav class="kanban-section-bar"><div class="kanban-section-bar__links">${links}</div><button class="ui-button kanban-section-bar__all">Collapse all</button></nav>` +
        `${sections}</div></div></div></div>`
    );
}

const CASES: Array<[number, number]> = [
    [480, 1],
    [300, 1],
    [220, 1],
    [300, 1.5],
];

/** The widths and zooms a narrow pane is checked at: 168 and 260 px, at 100% and 200%. */
const NARROW: Array<[number, number]> = [
    [168, 1],
    [168, 2],
    [260, 1],
    [260, 2],
];

const MEASURE = `
const result = {};
const brokenWords = (el) => {
  const bad = [];
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  let node;
  while ((node = walker.nextNode())) {
    const text = node.textContent;
    const parts = text.split(/(\\s+)/);
    let offset = 0;
    for (const part of parts) {
      if (part.trim()) {
        const range = document.createRange();
        range.setStart(node, offset);
        range.setEnd(node, offset + part.length);
        if (range.getClientRects().length > 1) bad.push(part);
      }
      offset += part.length;
    }
  }
  return bad;
};
const lineCount = (el) => {
  const range = document.createRange();
  range.selectNodeContents(el);
  return new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size;
};
for (const c of document.querySelectorAll('.kanban-container')) {
  const board = c.querySelector('.kanban-board');
  const bar = c.querySelector('.kanban-section-bar');
  const link = c.querySelector('.kanban-section-bar__link');
  board.style.setProperty('--kanban-bar-h', bar.offsetHeight + 'px');
  const boardRight = board.getBoundingClientRect().right;
  const past = (el) => el.getBoundingClientRect().right - boardRight;
  const cut = (sel) => [...c.querySelectorAll(sel)].filter((n) => n.scrollWidth - n.clientWidth > 1).length;
  const readable = [...c.querySelectorAll('.kanban-section-bar__name,.kanban-column__label,.kanban-section-bar__all')];
  const broken = readable.flatMap((el) => brokenWords(el).map((w) => el.className + ':' + w));
  const maxLabelLines = Math.max(...[...c.querySelectorAll('.kanban-column__label')].map(lineCount));
  const button = c.querySelector('.kanban-section-bar__all');
  const buttonLines = lineCount(button);
  const buttonBox = button.getBoundingClientRect();
  const headTop = c.querySelector('.kanban-column__head').getBoundingClientRect().top;
  const buttonOverlap = Math.max(0, buttonBox.bottom - headTop);
  const textRange = document.createRange();
  textRange.selectNodeContents(button);
  const textBottom = Math.max(0, ...[...textRange.getClientRects()].map((r) => r.bottom));
  const buttonSpill = Math.max(0, textBottom - buttonBox.bottom);
  const textPastOf = (el) => {
    const range = document.createRange();
    range.selectNodeContents(el);
    return Math.max(0, ...[...range.getClientRects()].map((r) => r.right - boardRight));
  };
  let textPast = 0;
  let textPastWhat = '';
  for (const el of readable) {
    const over = textPastOf(el);
    if (over > textPast) { textPast = over; textPastWhat = el.className + ' ' + el.textContent.trim(); }
  }
  const linksEl = c.querySelector('.kanban-section-bar__links');
  const linksSideways = linksEl.scrollWidth - linksEl.clientWidth;
  const namePastChip = Math.max(0, ...[...c.querySelectorAll('.kanban-section-bar__name')].map((n) => {
    const range = document.createRange();
    range.selectNodeContents(n);
    const edge = n.closest('.kanban-section-bar__link').getBoundingClientRect().right;
    return Math.max(0, ...[...range.getClientRects()].map((r) => r.right - edge));
  }));
  const pastCell = (n) => {
    const range = document.createRange();
    range.selectNodeContents(n);
    const edge = n.closest('.kanban-stage-strip__stage').getBoundingClientRect().right;
    return Math.max(0, ...[...range.getClientRects()].map((r) => r.right - edge));
  };
  const stripNames = [...c.querySelectorAll('.kanban-stage-strip__name')];
  const stripBroken = stripNames.flatMap((el) => brokenWords(el).map((w) => el.className + ':' + w));
  const phrases = stripNames.filter((n) => /\\s/.test(n.textContent));
  const stripPast = Math.max(0, ...phrases.map(pastCell));
  const ready = stripNames.find((n) => n.textContent === 'Ready to merge');
  const readyLines = ready ? lineCount(ready) : 0;
  const readyPast = ready ? pastCell(ready) : 0;
  const medium = stripNames.find((n) => n.textContent === 'Development');
  const mediumPast = medium ? pastCell(medium) : 0;
  const before = { barTop: bar.getBoundingClientRect().top - board.getBoundingClientRect().top, barHeight: bar.getBoundingClientRect().height, linkHeight: link.getBoundingClientRect().height, nameCut: cut('.kanban-section-bar__name'), labelCut: cut('.kanban-column__label'), namePast: Math.max(0, ...[...c.querySelectorAll('.kanban-section-bar__name')].map(past)), labelPast: Math.max(0, ...[...c.querySelectorAll('.kanban-column__label')].map(past)), namePastChip, linksSideways, buttonPast: past(button), broken, stripBroken, stripPast, readyLines, readyPast, mediumPast, maxLabelLines, buttonLines, buttonOverlap, buttonSpill, textPast, textPastWhat };
  board.scrollTop = 400;
  const boardRect = board.getBoundingClientRect(), barRect = bar.getBoundingClientRect();
  const barAfter = bar.getBoundingClientRect();
  // A section whose top is 40px above the bar's bottom edge and whose end is far below: its head is stuck, so it
  // must sit at the bar's bottom edge (a head at the list's top edge would be behind the bar).
  const target = c.querySelectorAll('.kanban-column')[3];
  board.scrollTop += target.getBoundingClientRect().top - barAfter.bottom + 40;
  const head = target.querySelector('.kanban-column__head').getBoundingClientRect();
  const headGap = head.top - bar.getBoundingClientRect().bottom;
  result[c.id] = {
    ...before,
    scrolled: board.scrollTop > 0,
    barTopAfter: barRect.top - boardRect.top,
    headGap,
    sideways: board.scrollWidth - board.clientWidth,
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    barTop: number;
    barHeight: number;
    linkHeight: number;
    nameCut: number;
    labelCut: number;
    namePast: number;
    labelPast: number;
    namePastChip: number;
    linksSideways: number;
    buttonPast: number;
    broken: string[];
    stripBroken: string[];
    stripPast: number;
    readyLines: number;
    readyPast: number;
    mediumPast: number;
    maxLabelLines: number;
    buttonLines: number;
    buttonOverlap: number;
    buttonSpill: number;
    textPast: number;
    textPastWhat: string;
    scrolled: boolean;
    barTopAfter: number;
    headGap: number;
    sideways: number;
}

let measured: Record<string, Measured> = {};

if (BROWSER) beforeAll(async () => {
    const longName = [...NAMES, "AwaitingImplementation"];
    const html = [
        ...CASES.map(([w, z]) => pane(`w${w}z${z}`, w, z)),
        ...NARROW.map(([w, z]) => pane(`w${w}z${z}`, w, z, NAMES, NAMES)),
        ...NARROW.map(([w, z]) => pane(`long${w}z${z}`, w, z, longName, longName)),
        pane("wide168z2", 168, 2, longName, longName),
        pane("strip168z2", 168, 2, NAMES, [...NAMES, "Ready to merge", "AwaitingImplementation"]),
        pane("medium168z2", 168, 2, NAMES, [...NAMES, "Development"]),
        pane("medium260z2", 260, 2, NAMES, [...NAMES, "Development"]),
    ].join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}\n#wide168z2 .kanban-section-bar__name,#wide168z2 .kanban-column__label,#wide168z2 .kanban-stage-strip__name{font-family:"Arial Black","Arial Bold",Impact,sans-serif}</style>${html}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 700, height: 2400 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("Kanban section bar", () => {
    it("stays at the top of the list while it scrolls", () => {
        for (const [w, z] of CASES) {
            const m = measured[`w${w}z${z}`];
            expect(m.scrolled, `list scrolled at ${w}px, zoom ${z}`).toBe(true);
            expect(Math.abs(m.barTopAfter), `bar's top after scrolling at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
        }
    });

    it("wraps its links onto more lines when they do not fit", () => {
        expect(measured["w300z1"].barHeight).toBeGreaterThan(measured["w300z1"].linkHeight * 1.5);
        expect(measured["w220z1"].barHeight).toBeGreaterThanOrEqual(measured["w300z1"].barHeight);
    });

    it("keeps to 6rem, scrolling inside itself past that", () => {
        // The page's root font is 16px; the pane's zoom scales the bar's drawn height with it.
        for (const [w, z] of CASES) expect(measured[`w${w}z${z}`].barHeight, `bar's height at ${w}px, zoom ${z}`).toBeLessThanOrEqual(6 * 16 * z + 1);
    });

    it("never scrolls the list sideways", () => {
        for (const [w, z] of CASES) expect(measured[`w${w}z${z}`].sideways, `${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
    });

    it("keeps a section's stuck head just under it, not behind it", () => {
        for (const [w, z] of CASES) expect(Math.abs(measured[`w${w}z${z}`].headGap), `head's top against the bar's bottom at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
    });

    it("wraps names, labels and Collapse all inside 168 and 260 px panes", () => {
        for (const [w, z] of NARROW) {
            const m = measured[`w${w}z${z}`];
            expect(m.sideways, `list sideways at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
            expect(m.nameCut, `section names clipped at ${w}px, zoom ${z}`).toBe(0);
            expect(m.labelCut, `column labels clipped at ${w}px, zoom ${z}`).toBeLessThanOrEqual(0);
            expect(m.namePast, `section name past the pane at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
            expect(m.labelPast, `column label past the pane at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
            expect(m.textPast, `column text past the pane at ${w}px, zoom ${z} (${m.textPastWhat})`).toBeLessThanOrEqual(1);
            expect(m.buttonPast, `Collapse all past the pane at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
            // A short label breaks only between words. One letter per line, or "Backl/og", fails here.
            expect(m.broken, `words split mid-word at ${w}px, zoom ${z}`).toEqual([]);
            expect(m.stripBroken, `strip names split mid-word at ${w}px, zoom ${z}`).toEqual([]);
            expect(m.stripPast, `a strip phrase past its cell at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
            expect(m.maxLabelLines, `column label lines at ${w}px, zoom ${z}`).toBeLessThanOrEqual(4);
            expect(m.buttonLines, `Collapse all lines at ${w}px, zoom ${z}`).toBeLessThanOrEqual(2);
            expect(m.buttonOverlap, `Collapse all over the next section at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
            expect(m.buttonSpill, `Collapse all text outside its box at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
        }
    });

    it("breaks a long unbroken stage name inside the chip and the column", () => {
        for (const [w, z] of NARROW) {
            const m = measured[`long${w}z${z}`];
            const ordinary = [...m.broken, ...m.stripBroken].filter((part) => !part.includes("AwaitingImplementation"));
            expect(m.sideways, `list sideways at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
            expect(m.linksSideways, `section bar sideways at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
            expect(m.namePastChip, `name past its chip at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
            expect(m.textPast, `text past the pane at ${w}px, zoom ${z} (${m.textPastWhat})`).toBeLessThanOrEqual(1);
            expect(ordinary, `short names split mid-word at ${w}px, zoom ${z}`).toEqual([]);
            if (w === 168 && z === 2) {
                expect(m.broken.some((part) => part.includes("AwaitingImplementation"))).toBe(true);
                expect(m.stripBroken.some((part) => part.includes("AwaitingImplementation"))).toBe(true);
            }
        }
    });

    it("keeps a short name whole on a wide face at 168 px / 200%", () => {
        const m = measured.wide168z2;
        // The bar, column and strip names keep their whole words on a wide face: only a word longer
        // than a normal stage word carries the break class, and on this synthetic wide face an
        // ordinary strip word clips at its cell instead of splitting.
        const ordinary = [...m.broken, ...m.stripBroken].filter((part) => !part.includes("AwaitingImplementation"));
        expect(ordinary, `short names split on a wide face (${ordinary.join(", ")})`).toEqual([]);
        expect(m.broken.some((part) => part.includes("AwaitingImplementation"))).toBe(true);
        expect(m.stripBroken.some((part) => part.includes("AwaitingImplementation"))).toBe(true);
        expect(m.linksSideways, "section bar scrolls sideways").toBeLessThanOrEqual(1);
    });

    it("breaks a medium custom stage name only where it does not fit its cell", () => {
        const narrow = measured.medium168z2;
        expect(narrow.stripBroken.some((part) => part.includes("Development")), "Development breaks inside its cell at 168 px / 200%").toBe(true);
        expect(narrow.mediumPast, "Development past its cell at 168 px / 200%").toBeLessThanOrEqual(1);
        expect(narrow.stripBroken.filter((part) => !part.includes("Development")), "ordinary strip names stay whole").toEqual([]);
        expect(narrow.sideways, "list sideways at 168 px / 200%").toBeLessThanOrEqual(1);
        // Where the rendered word fits the cell, it stays whole.
        const wider = measured.medium260z2;
        expect(wider.stripBroken.some((part) => part.includes("Development")), "Development fits whole at 260 px / 200%").toBe(false);
        expect(wider.mediumPast, "Development past its cell at 260 px / 200%").toBeLessThanOrEqual(1);
    });

    it("wraps a stage-strip phrase between words at 168 px / 200%", () => {
        const m = measured.strip168z2;
        const ordinary = m.stripBroken.filter((part) => !part.includes("AwaitingImplementation"));
        expect(m.readyLines, "Ready to merge stays on one line").toBeGreaterThan(1);
        expect(m.readyPast, "Ready to merge past its cell").toBeLessThanOrEqual(1);
        expect(m.stripPast, "a strip phrase past its cell").toBeLessThanOrEqual(1);
        expect(ordinary, `short strip names split (${ordinary.join(", ")})`).toEqual([]);
        expect(m.stripBroken.some((part) => part.includes("AwaitingImplementation"))).toBe(true);
        expect(m.sideways, "list scrolls sideways").toBeLessThanOrEqual(1);
    });
});
