// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Metrics toolbar's window switch (7 / 30 / 90 days), measured in a real browser: where its options wrap, each
 * line starts at one left edge and none runs past the pane. Skips with no browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const sheet = (...path: string[]) =>
    sass.compile(join(__dirname, ...path), { loadPaths: [join(__dirname, "../../..")] }).css;
const css = [sheet("../../element/ui/ui.scss"), sheet("dream-metrics-manager.scss")].join("\n");
const TOKENS = `:root{--ui-height:22px;--ui-pad-x:8px;--ui-pad-y:3px;--ui-font-size:11px;--ui-gap:4px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--leading-tight:1.2}
body{margin:0;font:11px monospace}`;
const MEASURE = `
const out = {};
for (const pane of document.querySelectorAll("[data-case]")) {
  const box = (e) => { const r = e.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top }; }; // perf:allow-layout-read — measured once in the test's own browser
  out[pane.dataset.case] = { pane: box(pane), options: [...pane.querySelectorAll(".ui-segmented-option")].map(box) };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;
const pane = (name: string, width: number, zoom: number) =>
    `<div data-case="${name}" style="width:${width}px"><div class="metrics-toolbar" style="zoom:${zoom}"><div class="ui-segmented" role="radiogroup">` +
    ["7 days", "30 days", "90 days"]
        .map((label) => `<button type="button" class="ui-segmented-option" role="radio" aria-checked="false">${label}</button>`)
        .join("") +
    `</div></div></div>`;

type Box = { left: number; right: number; top: number };
type Measured = { pane: Box; options: Box[] };

describe.skipIf(!BROWSER)("the metrics window switch's layout", () => {
    it("starts each wrapped line at the same left edge, inside the pane, and joins the options on one line", async () => {
        const cases = pane("narrow", 80, 1) + pane("zoomed", 170, 2) + pane("wide", 600, 1);
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${cases}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<Record<"narrow" | "zoomed" | "wide", Measured>>(BROWSER!, html, { width: 800, height: 600 });

        for (const { pane, options } of [r.narrow, r.zoomed]) {
            expect(new Set(options.map((o) => o.top)).size, "the options wrap").toBe(3);
            for (const option of options) {
                expect(Math.abs(option.left - pane.left), JSON.stringify(options)).toBeLessThanOrEqual(0.5);
                expect(option.right).toBeLessThanOrEqual(pane.right + 0.5);
            }
        }
        const [first, second] = r.wide.options;
        expect(second.top).toBe(first.top);
        expect(first.right - second.left, "neighbours share one line").toBeCloseTo(1, 1);
    });
});
