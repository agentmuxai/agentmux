// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The open factory in the box a pane gives it: it takes the pane's width, so a checkpoint's rule opens beside the chart in a
 * wide pane and under it in a narrow one, and a chart taller than the pane can be scrolled to its end.
 * Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = ["../../block/block.scss", "../../element/ui/ui.scss", "factory.scss"]
    .map((sheet) => sass.compile(join(__dirname, sheet)).css)
    .join("\n");

const TOKENS = `:root{--space-1:4px;--space-2:8px;--space-3:12px;--radius-sm:0;--radius-md:0;--radius-full:9999px}
*{box-sizing:border-box} body{margin:0;font:13px Arial,sans-serif}`;

const PANES = { wide: 1200, narrow: 440 };
const HEIGHT = 500;
/** The laid-out chart, taller than the pane, as the graph sizes its stage. */
const CHART = { wide: 600, narrow: 360, height: 1500 };

/** As BlockFrame nests a view: the content box is a flex row and the view's own place has no box. */
const pane = (name: string, width: number) => `<div style="width:${width}px;height:${HEIGHT}px"><div class="block">
  <div class="block-content block-no-padding"><div class="pane-view-host">
    <div class="factory${name === "narrow" ? " factory--narrow" : ""}" id="${name}">
      <div class="factory-toolbar">Factory</div>
      <div class="factory-main">
        <div class="factory-graph${name === "narrow" ? " factory-graph--narrow" : ""}"><div class="factory-graph__canvas">
          <div class="factory-graph__stage" style="width:${CHART[name as keyof typeof PANES]}px;height:${CHART.height}px"></div>
        </div></div>
        <aside class="factory-detail">The rule</aside>
      </div>
    </div>
  </div></div>
</div></div>`;

const MEASURE = `
const results = {};
for (const name of ${JSON.stringify(Object.keys(PANES))}) {
  const view = document.getElementById(name);
  const graph = view.querySelector(".factory-graph").getBoundingClientRect();
  const rule = view.querySelector(".factory-detail").getBoundingClientRect();
  view.scrollTop = 100000;
  results[name] = {
    width: view.getBoundingClientRect().width,
    height: view.getBoundingClientRect().height,
    scrolled: view.scrollTop,
    beside: rule.left >= graph.right && rule.top < graph.bottom,
    under: rule.top >= graph.bottom,
  };
}
const out = document.createElement("pre");
out.id = "result";
out.textContent = JSON.stringify(results);
document.body.appendChild(out);
`;

type Measure = { width: number; height: number; scrolled: number; beside: boolean; under: boolean };
let measured: Record<keyof typeof PANES, Measure>;

beforeAll(async () => {
    if (!BROWSER) return;
    const panes = Object.entries(PANES).map(([name, width]) => pane(name, width)).join("");
    const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${panes}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
    measured = await measureInBrowser(BROWSER, html, { width: 1300, height: 1100 });
}, 90_000);

describe("the open factory in its pane", () => {
    it.each(Object.entries(PANES))("takes the %s pane's width and height, and scrolls what does not fit", (name, width) => {
        if (!BROWSER) return;
        const view = measured[name as keyof typeof PANES];
        expect(view.width).toBe(width);
        expect(view.height).toBe(HEIGHT);
        expect(view.scrolled).toBeGreaterThan(0);
    });

    it("opens a checkpoint's rule beside the chart in a wide pane and under it in a narrow one", () => {
        if (!BROWSER) return;
        expect(measured.wide.beside).toBe(true);
        expect(measured.narrow.under).toBe(true);
    });
});
