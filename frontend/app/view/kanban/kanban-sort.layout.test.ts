// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Kanban section head with its sort button at the narrowest wide column (SPEC_KANBAN_SECTION_SORT_2026_12_20.md
 * D11), measured in a real browser: at 100% and 200% zoom the stage name and the count's text truncate with ellipses
 * to fit (including a populated Review header), and the 24px sort button and the collapse chevron stay inside the
 * head on one line, with the stage-colour dot shown. Compiles the real `kanban.scss`; skips, rather than fails, on a
 * machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";
import { stageNameBreaks } from "./kanban-stage-name";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "kanban.scss")).css;

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#333;--main-bg-color:#222;
--font-sans:Arial,sans-serif;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--text-xl:18px;--text-2xl:20px;--leading-tight:1.2;
--space-1:4px;--space-2:8px;--space-3:12px;--radius-full:999px;--radius-sm:3px;--z-tab-name:3;--kanban-stage:#4a90d9;
--duration-quick:0s;--ui-height:26px;--ui-icon-size:12px;--ui-font-size:12px;--ui-pad-y:4px;--ui-pad-x:12px}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}.pane{margin:6px 0}
.ui-button{display:inline-flex;align-items:center;justify-content:center;box-sizing:border-box;white-space:nowrap;padding:0;border:1px solid transparent;background:none;color:inherit;font:inherit}
.ui-icon-button{width:var(--ui-height);padding:0}
.kanban-column__label i,.ui-button i{display:inline-block;width:0.75em;height:0.75em}`;

const NAMES = ["Needs you", "Backlog", "In Research", "Spec'd", "In progress", "Review", "Merged", "AwaitingImplementation"];
const REVIEW_COUNT = "12 · 3 specs · oldest 3h · over 5";

function head(n: string, count = "3"): string {
    const label = `kanban-column__label${stageNameBreaks(n) ? " kanban-column__label--break" : ""}`;
    return (
        `<div class="kanban-column__head">` +
        `<span class="${label}">${n}</span>` +
        `<span class="kanban-column__count">${count}</span>` +
        `<span class="kanban-column__sort-slot"><div class="menu-anchor">` +
        `<span class="kanban-column__sort-wrap"><div class="ui-tooltip-anchor">` +
        `<button type="button" class="ui-button ui-tone-quiet ui-icon-button kanban-column__sort" aria-label="Sort ${n}: manual order">` +
        `<i class="fa-solid fa-sort"></i></button></div>` +
        `<i class="fa-solid fa-arrow-down kanban-column__sort-dir"></i></span></div></span>` +
        `<button type="button" class="ui-button ui-tone-quiet ui-icon-button kanban-column__collapse">` +
        `<i class="fa-solid fa-chevron-left"></i></button>` +
        `</div>`
    );
}

function pane(id: string, zoom: number): string {
    const sections = NAMES.map((n) => {
        const count = n === "Review" ? REVIEW_COUNT : "3";
        return `<section class="kanban-column" data-stage-id="${n}">${head(n, count)}<div class="kanban-column__list"><div style="height:60px"></div></div></section>`;
    }).join("");
    // A wide board: eight columns across 1360 CSS px, so each track is the 160px minimum.
    return (
        `<div class="pane" style="zoom:${zoom}"><div class="kanban-container" id="${id}" style="width:1360px;height:420px">` +
        `<div class="kanban" style="display:flex;flex-direction:column;height:100%"><div class="kanban-board">${sections}</div></div>` +
        `</div></div>`
    );
}

const MEASURE = `
const result = {};
for (const c of document.querySelectorAll('.kanban-container')) {
  const heads = [...c.querySelectorAll('.kanban-column__head')];
  const overflow = [];
  const truncated = [];
  const truncatedCounts = [];
  const overlaps = [];
  let overflowEllipsis = 0;
  let countEllipsis = 0;
  let dots = 0;
  let buttonSize = '';
  let reviewLabelWidth = 0;
  for (const h of heads) {
    const hr = h.getBoundingClientRect();
    const name = h.querySelector('.kanban-column__label');
    const count = h.querySelector('.kanban-column__count');
    const sort = h.querySelector('.kanban-column__sort');
    const collapse = h.querySelector('.kanban-column__collapse');
    const cr = count.getBoundingClientRect(), sr = sort.getBoundingClientRect(), xr = collapse.getBoundingClientRect();
    if (getComputedStyle(name).textOverflow === 'ellipsis') overflowEllipsis++;
    if (getComputedStyle(count).textOverflow === 'ellipsis') countEllipsis++;
    if (getComputedStyle(name, '::before').display === 'inline-block') dots++;
    if (name.scrollWidth > name.clientWidth + 1) truncated.push(name.textContent.trim());
    if (count.scrollWidth > count.clientWidth + 1) truncatedCounts.push(count.textContent.trim());
    if (name.textContent.trim() === 'Review') reviewLabelWidth = Math.round(name.getBoundingClientRect().width);
    if (name.getBoundingClientRect().right > cr.left + 1) overlaps.push(name.textContent.trim() + ':label/count');
    if (cr.right > sr.left + 1) overlaps.push(name.textContent.trim() + ':count/sort');
    if (sr.right > xr.left + 1) overlaps.push(name.textContent.trim() + ':sort/collapse');
    for (const [what, r] of [['count', cr], ['sort', sr], ['collapse', xr]]) {
      if (r.left < hr.left - 1 || r.right > hr.right + 1 || r.top < hr.top - 1 || r.bottom > hr.bottom + 1) {
        overflow.push(what + ':' + name.textContent.trim());
      }
    }
    if (sort.scrollWidth > sort.clientWidth + 1 || sr.width < 23 || sr.height < 23) overflow.push('sort-size');
    buttonSize = Math.round(sr.width) + 'x' + Math.round(sr.height);
  }
  const board = c.querySelector('.kanban-board');
  result[c.id] = { headCount: heads.length, overflow, truncated, truncatedCounts, overlaps, overflowEllipsis, countEllipsis, dots, buttonSize, reviewLabelWidth, sideways: board.scrollWidth - board.clientWidth };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    headCount: number;
    overflow: string[];
    truncated: string[];
    truncatedCounts: string[];
    overlaps: string[];
    overflowEllipsis: number;
    countEllipsis: number;
    dots: number;
    buttonSize: string;
    reviewLabelWidth: number;
    sideways: number;
}

const CASES: Array<[string, number]> = [
    ["wide100", 1],
    ["wide200", 2],
];

let measured: Record<string, Measured> = {};

beforeAll(async () => {
    if (!BROWSER) return;
    // At 200% zoom the same CSS layout (1360px wide, 160px columns) draws twice as large.
    const html = CASES.map(([id, zoom]) => pane(id, zoom)).join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${html}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 2900, height: 1400 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("Kanban section head with the sort button", () => {
    it("keeps the name, count, 24px sort button and collapse chevron inside the narrowest wide head at 100% and 200%", () => {
        expect(measured.wide100.headCount).toBe(8);
        expect(measured.wide200.headCount).toBe(8);
        for (const id of ["wide100", "wide200"]) {
            const m = measured[id];
            expect(m.overflow, `${id}: controls outside the head`).toEqual([]);
            expect(m.overlaps, `${id}: controls or text over each other`).toEqual([]);
            expect(m.overflowEllipsis, `${id}: labels with ellipsis`).toBe(8);
            expect(m.countEllipsis, `${id}: counts with ellipsis`).toBe(8);
            expect(m.truncated, `${id}: truncated labels`).toContain("AwaitingImplementation");
            // Only Review's populated statistics clip; the plain one-digit counts stay whole.
            expect(m.truncatedCounts, `${id}: truncated counts`).toEqual([REVIEW_COUNT]);
            expect(m.dots, `${id}: stage-colour dots`).toBe(8);
            expect(m.reviewLabelWidth, `${id}: Review label keeps room`).toBeGreaterThanOrEqual(38);
            expect(m.sideways, `${id}: board scrolls sideways`).toBeLessThanOrEqual(1);
        }
        // At 100% the button is the 24px target.
        expect(measured.wide100.buttonSize).toBe("24x24");
    });
});
