// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The picker's search and sort, measured in a real browser: in a narrow pane each takes its own row, so the search
 * box is never squeezed away and the sort menu stays inside the bar. Its placeholder and chosen option also fit the
 * room they get, without truncation. Skips with no browser.
 */

import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "./layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const sheet = (...path: string[]) =>
    sass.compile(join(__dirname, ...path), { loadPaths: [join(__dirname, "../../..")] }).css;
const css = [
    sheet("../../../element/ui/ui.scss"),
    sheet("../styles/_picker.scss"),
    sheet("../styles/_responsive.scss"),
].join("\n");
const EN = JSON.parse(readFileSync(resolve(__dirname, "../../../i18n/locales/en.json"), "utf8")) as Record<string, string>;
const LABEL = (key: string) => EN[key];
const SORT_OPTIONS = ["recent", "name", "type"].map((key) => ({ value: key, label: LABEL(`agentPicker.filterBar.${key}`) }));
const TOKENS = `:root{--space-1:4px;--space-2:8px;--space-3:12px;--space-4:16px;--text-2xs:10px;--text-sm:12px;
--ui-height:22px;--ui-font-size:12px;--radius-sm:4px;--main-text-color:#111;--secondary-text-color:#555;--border-color:#ccc;
--main-bg-color:#fff;--accent-color:#06f;--highlight-bg-color:#eee;--placeholder-text-color:#888}
*{box-sizing:border-box}body{margin:0;font:12px Consolas,monospace}`;
const MEASURE = `
const out = {};
const canvas = document.createElement("canvas");
const ctx = canvas.getContext("2d");
const textWidth = (el, text) => {
  const cs = getComputedStyle(el);
  ctx.font = cs.fontStyle + " " + cs.fontWeight + " " + cs.fontSize + " " + cs.fontFamily;
  return ctx.measureText(text).width;
};
for (const pane of document.querySelectorAll("[data-case]")) {
  const box = (s) => { const r = pane.querySelector(s).getBoundingClientRect(); return { top: r.top, bottom: r.bottom, left: r.left, right: r.right, width: r.width }; }; // perf:allow-layout-read — measured once in the test's own browser
  const input = pane.querySelector(".ui-filter-input");
  const select = pane.querySelector(".agent-picker-sort-select");
  const z = Number(pane.dataset.zoom) || 1;
  out[pane.dataset.case] = {
    bar: box(".agent-picker-filter-bar"), filter: box(".agent-picker-filter"), sort: box(".agent-picker-sort"),
    select: box(".agent-picker-sort-select"), input: box(".ui-filter-input"),
    placeholderWidth: textWidth(input, input.placeholder),
    longestOptionWidth: Math.max(...[...select.options].map((o) => textWidth(select, o.textContent || ""))),
    layoutInputWidth: input.getBoundingClientRect().width / z,
    layoutSelectWidth: select.getBoundingClientRect().width / z,
  };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;
const pane = (width: number, zoom: number) =>
    `<div data-case="w${width}z${zoom}" data-zoom="${zoom}" style="width:${width}px"><div class="agent-pane" style="container-type:inline-size;container-name:agent-pane">` +
    `<div class="agent-view" style="zoom:${zoom}"><div class="agent-picker">` +
    `<div class="agent-picker-filter-bar"><span class="ui-filter agent-picker-filter"><i class="ui-search-icon"></i>` +
    `<input class="ui-filter-input" placeholder="${LABEL("agentPicker.filterBar.placeholder")}"></span><label class="agent-picker-sort">` +
    `<span class="agent-picker-sort-label">${LABEL("agentPicker.filterBar.sort")}</span><select class="agent-picker-sort-select">` +
    SORT_OPTIONS.map((o) => `<option value="${o.value}">${o.label}</option>`).join("") +
    `</select></label></div></div></div></div></div>`;

type Box = { top: number; bottom: number; left: number; right: number; width: number };
type Measured = {
    bar: Box;
    filter: Box;
    sort: Box;
    select: Box;
    input: Box;
    placeholderWidth: number;
    longestOptionWidth: number;
    layoutInputWidth: number;
    layoutSelectWidth: number;
};

const WIDTHS = [240, 300, 400];
const ZOOMS = [1, 2];

async function measureAll(): Promise<Record<string, Measured>> {
    const panes = ZOOMS.flatMap((z) => WIDTHS.map((w) => pane(w, z))).join("");
    const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${panes}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
    return measureInBrowser<Record<string, Measured>>(BROWSER!, html, { width: 900, height: 1400 });
}

describe.skipIf(!BROWSER)("the agent picker's search and sort", () => {
    it("stays inside the bar with nothing overlapping, on two rows when narrow and one when not", async () => {
        const r = await measureAll();
        for (const zoom of ZOOMS) {
            for (const width of WIDTHS) {
                const name = `w${width}z${zoom}`;
                const { bar, filter, sort, select, input } = r[name];
                const oneRow = width === 400 && zoom === 1;
                expect(filter.left, name).toBeGreaterThanOrEqual(bar.left);
                for (const part of [filter, sort, select, input]) expect(part.right, name).toBeLessThanOrEqual(bar.right + 0.5);
                if (oneRow) {
                    expect(sort.left, name).toBeGreaterThanOrEqual(filter.right);
                    expect(filter.width, name).toBeGreaterThan(120);
                } else {
                    expect(sort.top, name).toBeGreaterThanOrEqual(filter.bottom);
                    expect(filter.width, name).toBeGreaterThan(bar.width * 0.7);
                }
            }
        }
    });

    it("fits the placeholder and the chosen sort option at 240 and 300px at 200% zoom", async () => {
        const r = await measureAll();
        for (const width of [240, 300]) {
            const name = `w${width}z2`;
            const { placeholderWidth, longestOptionWidth, layoutInputWidth, layoutSelectWidth } = r[name];
            expect(layoutInputWidth, `${name}: search placeholder truncated`).toBeGreaterThanOrEqual(placeholderWidth - 0.5);
            expect(layoutSelectWidth, `${name}: sort option truncated`).toBeGreaterThanOrEqual(longestOptionWidth + 16);
        }
    });
});
