// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The chart's line as a browser lays it out: it runs from the box above to the box below, and stops at both, whatever the
 * thickness of a step's border.
 * Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "factory-flow.scss")).css;

const TOKENS = `:root{--space-1:4px;--space-2:8px;--space-3:12px;--radius-sm:0;--radius-full:9999px;
--border-color:#888;--secondary-text-color:#777;--accent-color:#36f}
body{margin:0;font:13px Arial,sans-serif}`;

const KINDS = ["stage", "person", "stage", "check", "person"];

const MEASURE = `
const steps = [...document.querySelectorAll(".factory-flow__step")];
const joins = steps.slice(1).map((step, i) => {
  const line = getComputedStyle(step, "::before");
  const box = step.getBoundingClientRect();
  const bottom = box.bottom - parseFloat(getComputedStyle(step).borderBottomWidth) - parseFloat(line.bottom);
  return { startsAt: bottom - parseFloat(line.height) - steps[i].getBoundingClientRect().bottom, endsAt: bottom - box.top };
});
const out = document.createElement("pre");
out.id = "result";
out.textContent = JSON.stringify(joins);
document.body.appendChild(out);
`;

let joins: { startsAt: number; endsAt: number }[];

beforeAll(async () => {
    if (!BROWSER) return;
    const items = KINDS.map((kind) => `<li class="factory-flow__step factory-flow__step--${kind}">Step</li>`).join("");
    const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style><ol class="factory-flow__line">${items}</ol><script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
    joins = await measureInBrowser(BROWSER, html, { width: 600, height: 800 });
}, 90_000);

describe("the chart's line", () => {
    it("runs from the box above to the box below, into neither", () => {
        if (!BROWSER) return;
        expect(joins).toHaveLength(KINDS.length - 1);
        for (const join of joins) {
            expect(join.startsAt).toBeCloseTo(0, 1);
            expect(join.endsAt).toBeCloseTo(0, 1);
        }
    });
});
