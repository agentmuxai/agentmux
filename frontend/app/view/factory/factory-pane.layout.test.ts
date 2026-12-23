// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The open factory in the box a pane gives it: it takes the pane's width, so a checkpoint's rule opens beside the chart in a
 * wide pane and after it in a narrow one, a chart taller than the pane can be scrolled to its end, and the rule stays in view
 * wherever the chart is scrolled to. Docked over a narrow pane's foot, it is scrolled out of the way of a step pressed there.
 * Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../agent/components/layout-browser";
import { clearOfRule } from "./factory-rule-clear";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = ["../../block/block.scss", "../../element/ui/ui.scss", "factory.scss", "factory-flow.scss"]
    .map((sheet) => sass.compile(join(__dirname, sheet)).css)
    .join("\n");

const TOKENS = `:root{--space-1:4px;--space-2:8px;--space-3:12px;--radius-sm:0;--radius-md:0;--radius-full:9999px}
*{box-sizing:border-box} body{margin:0;font:13px Arial,sans-serif}`;

const PANES = { wide: 1200, narrow: 440 };
const HEIGHT = 500;

/** As BlockFrame nests a view: the content box is a flex row and the view's own place has no box. */
const pane = (name: string, width: number) => `<div style="width:${width}px;height:${HEIGHT}px"><div class="block">
  <div class="block-content block-no-padding"><div class="pane-view-host">
    <div class="factory${name === "narrow" ? " factory--narrow" : ""}" id="${name}">
      <div class="factory-toolbar">Factory</div>
      <div class="factory-main">
        <div class="factory-graph factory-flow"><ol class="factory-flow__line">${'<li class="factory-flow__step"><button>Stage</button></li>'.repeat(30)}</ol></div>
        <aside class="factory-detail">The rule</aside>
      </div>
    </div>
  </div></div>
</div></div>`;

const MEASURE = `
const results = {};
for (const name of ${JSON.stringify(Object.keys(PANES))}) {
  const view = document.getElementById(name);
  const detail = view.querySelector(".factory-detail");
  const inView = () => {
    const rule = detail.getBoundingClientRect();
    const box = view.getBoundingClientRect();
    return rule.top >= box.top && rule.bottom <= box.bottom;
  };
  const graph = view.querySelector(".factory-graph").getBoundingClientRect();
  const beside = detail.getBoundingClientRect().left >= graph.right && detail.getBoundingClientRect().top < graph.bottom;
  const inViewAtTop = inView();
  const gapAtTop = Math.round(view.getBoundingClientRect().bottom - detail.getBoundingClientRect().bottom);
  view.scrollTop = 100000;
  results[name] = {
    width: view.getBoundingClientRect().width,
    height: view.getBoundingClientRect().height,
    scrolled: view.scrollTop,
    beside,
    after: detail.getBoundingClientRect().top >= view.querySelector(".factory-graph").getBoundingClientRect().bottom,
    inViewAtTop,
    gapAtTop,
    inViewAtEnd: inView(),
  };
}
// A step under the docked rule, one below the pane, and the last one: each as before and after it is pressed.
const narrow = document.getElementById("narrow");
const rule = narrow.querySelector(".factory-detail");
const steps = [...narrow.querySelectorAll("button")];
const clear = (step) => step.getBoundingClientRect().bottom <= rule.getBoundingClientRect().top;
narrow.scrollTop = 0;
const under = steps.findIndex((s) => s.getBoundingClientRect().bottom > rule.getBoundingClientRect().top);
results.pressed = [under, under + 3, steps.length - 1].map((index) => {
  narrow.scrollTop = 0;
  const before = clear(steps[index]);
  clearOfRule(steps[index]);
  return { before, after: clear(steps[index]), inPane: steps[index].getBoundingClientRect().top >= narrow.getBoundingClientRect().top };
});
// A step above the pane, as Shift+Tab reaches it.
narrow.scrollTop = 100000;
clearOfRule(steps[5]);
results.ringRoom = Math.round(steps[5].getBoundingClientRect().top - narrow.getBoundingClientRect().top);
const out = document.createElement("pre");
out.id = "result";
out.textContent = JSON.stringify(results);
document.body.appendChild(out);
`;

type Measure = { width: number; height: number; scrolled: number; beside: boolean; after: boolean; inViewAtTop: boolean; inViewAtEnd: boolean; gapAtTop: number };
let measured: Record<keyof typeof PANES, Measure> & { pressed: { before: boolean; after: boolean; inPane: boolean }[]; ringRoom: number };

beforeAll(async () => {
    if (!BROWSER) return;
    const panes = Object.entries(PANES).map(([name, width]) => pane(name, width)).join("");
    const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${panes}<script>window.addEventListener("load",()=>{${clearOfRule.toString()}\n${MEASURE}})</script>`;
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

    it("opens a checkpoint's rule beside the chart in a wide pane and after it in a narrow one", () => {
        if (!BROWSER) return;
        expect(measured.wide.beside).toBe(true);
        expect(measured.narrow.after).toBe(true);
    });

    it.each(Object.keys(PANES))("keeps the rule in view in the %s pane, at the top of the chart and at its end", (name) => {
        if (!BROWSER) return;
        const view = measured[name as keyof typeof PANES];
        expect(view.inViewAtTop).toBe(true);
        expect(view.inViewAtEnd).toBe(true);
    });

    it("scrolls a step pressed under the docked rule to above it", () => {
        if (!BROWSER) return;
        expect(measured.pressed).toEqual(Array(3).fill({ before: false, after: true, inPane: true }));
    });

    it("leaves room for the focus ring above a step scrolled down to", () => {
        if (!BROWSER) return;
        expect(measured.ringRoom).toBeGreaterThanOrEqual(3);
    });

    it("docks the rule on the narrow pane's bottom edge, with no strip of chart showing under it", () => {
        if (!BROWSER) return;
        expect(measured.narrow.gapAtTop).toBe(0);
    });
});
