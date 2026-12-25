// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A widget row with a long status, measured in a real browser: the widget's name keeps its words on one line, the
 * status wraps or drops onto a line of its own, and nothing runs past the row. Skips with no usable browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
const ui = sass.compile(join(__dirname, "../../../element/ui/ui.scss")).css;
const settings = sass.compile(join(__dirname, "../settings.scss")).css;
const TOKENS = `:root{--text-xs:11px;--text-sm:12px;--space-0-5:2px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;
--space-4:16px;--success-text-color:#2e7d32;--warning-text-color:#8a5a00;--error-text-color:#b00020;--main-text-color:#111;
--secondary-text-color:#555;--border-color:#ccc;--radius-md:6px;--duration-decorative-base:0.1s;--ease-standard:ease}
body{margin:0;font:13px sans-serif}.fa-solid{display:inline-block;width:1em}`;

const row = (name: string, width: number) =>
    `<div class="settings-section-body" data-case="${name}" style="width:${width}px">` +
    `<div class="widget-row"><div class="widget-row-head"><i class="fa-solid fa-note-sticky"></i>` +
    `<span class="widget-row-name">Changed one</span><span class="widget-row-version">1.2.0</span>` +
    `<span class="widget-row-kind">sandboxed</span>` +
    `<span class="widget-row-state state-changed">Changed since you approved it</span></div></div></div>`;

const MEASURE = `
const out = {};
for (const pane of document.querySelectorAll("[data-case]")) {
  const row = pane.querySelector(".widget-row");
  const head = row.querySelector(".widget-row-head");
  const name = row.querySelector(".widget-row-name");
  const state = row.querySelector(".widget-row-state");
  const box = (el) => { const r = el.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height }; }; // perf:allow-layout-read — measured once in the test's own browser
  const lines = (el) => {
    const range = document.createRange(); range.selectNodeContents(el);
    const rects = [...range.getClientRects()].filter((r) => r.width > 0 && r.height > 0);
    return [...new Set(rects.map((r) => Math.round(r.top)))].length;
  };
  out[pane.dataset.case] = {
    row: box(row), head: box(head), name: box(name), state: box(state),
    nameLines: lines(name), stateLines: lines(state),
    lineHeight: parseFloat(getComputedStyle(name).lineHeight) || 18,
  };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

interface Box {
    left: number;
    right: number;
    top: number;
    bottom: number;
    width: number;
    height: number;
}
interface Measured {
    row: Box;
    head: Box;
    name: Box;
    state: Box;
    nameLines: number;
    stateLines: number;
    lineHeight: number;
}

const WIDTHS = [225, 300, 360, 450, 700];

describe.skipIf(!BROWSER)("a widget's name when its status is long", () => {
    it("keeps the name whole and lets the status wrap or move below in a narrow row", async () => {
        const panes = WIDTHS.map((w) => row(`w${w}`, w)).join("");
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${ui}\n${settings}</style>${panes}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<Record<string, Measured>>(BROWSER!, html, { width: 900, height: 1200 });

        for (const width of WIDTHS) {
            const m = r[`w${width}`];
            const at = `${width}px`;
            expect(m.nameLines, `${at}: name split mid-word`).toBe(1);
            expect(m.name.height, `${at}: name one line tall`).toBeLessThanOrEqual(m.lineHeight * 1.5);
            expect(m.name.width, `${at}: name squeezed`).toBeGreaterThan(50);
            expect(m.name.left, `${at}: name left`).toBeGreaterThanOrEqual(m.row.left - 0.5);
            expect(m.name.right, `${at}: name right`).toBeLessThanOrEqual(m.row.right + 0.5);
            expect(m.state.left, `${at}: status left`).toBeGreaterThanOrEqual(m.row.left - 0.5);
            expect(m.state.right, `${at}: status right`).toBeLessThanOrEqual(m.row.right + 0.5);
            // Either it sits on a later line (possibly wrapped there), or it shares the line without touching the name.
            const below = m.state.top >= m.name.bottom - 0.5;
            if (below) expect(m.state.top, `${at}: status below name`).toBeGreaterThanOrEqual(m.name.bottom - 0.5);
            else expect(m.state.left, `${at}: status beside name`).toBeGreaterThanOrEqual(m.name.right - 0.5);
        }
        // A wide row keeps the whole head on one line.
        expect(r.w700.state.top).toBeLessThan(r.w700.name.bottom);
        expect(r.w700.stateLines).toBe(1);
    });
});
