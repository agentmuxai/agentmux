// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A long factory name keeps the toolbar inside a narrow pane: the picker shortens and the board link wraps.
 * Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const uiCss = sass.compile(join(__dirname, "../../element/ui/ui.scss")).css;
const paneCss = sass.compile(join(__dirname, "factory.scss")).css;

const TOKENS = `:root{
  --main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#444;
  --main-bg-color:#111;--radius-sm:0;--leading-tight:1.2;--text-xs:11px;--text-sm:12px;
  --space-1:4px;--space-2:8px;--space-3:12px;--space-1-5:6px;
}
*{box-sizing:border-box} body{margin:0;background:#000;color:#ddd;font:13px Arial,sans-serif}`;

const NAME = "Made-up knowledge factory with a very long name to wrap";
const WIDTHS = [168, 222, 900];

const pane = (width: number) => `<div id="case-${width}" style="width:${width}px;height:500px;position:relative">
  <div class="factory"><div class="factory-toolbar">
    <span class="factory-toolbar__label">Factory</span>
    <select class="ui-input"><option>${NAME}</option></select>
    <button class="ui-button">From a template…</button>
    <button class="ui-button">▶ Run</button>
    <button class="ui-button ui-button--link factory-board-link">Open Kanban board “${NAME}”</button>
  </div></div>
</div>`;

const MEASURE = `
const results = {};
for (const width of ${JSON.stringify(WIDTHS)}) {
  const box = document.getElementById("case-" + width).getBoundingClientRect();
  const past = (selector) => document.querySelector("#case-" + width + " " + selector).getBoundingClientRect().right - box.right;
  results[width] = { picker: past("select"), link: past(".factory-board-link") };
}
const out = document.createElement("pre");
out.id = "result";
out.textContent = JSON.stringify(results);
document.body.appendChild(out);
`;

let measured: Record<number, { picker: number; link: number }>;

beforeAll(async () => {
    if (!BROWSER) return;
    const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${uiCss}\n${paneCss}</style>${WIDTHS.map(pane).join("")}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
    measured = await measureInBrowser(BROWSER, html, { width: 1100, height: 900 });
}, 90_000);

describe("the Factory toolbar with a long factory name", () => {
    it.each(WIDTHS)("stays inside a %ipx pane", (width) => {
        if (!BROWSER) return;
        expect(measured[width].picker, "picker past the right edge").toBeLessThanOrEqual(0);
        expect(measured[width].link, "board link past the right edge").toBeLessThanOrEqual(0);
    });
});
