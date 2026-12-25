// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The memory's reach switch, measured in a real browser: in a pane narrower than "Every host on the network" the
 * option's words wrap inside the row instead of running past its edge. Skips with no browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
const sheet = (...path: string[]) =>
    sass.compile(join(__dirname, ...path), { loadPaths: [join(__dirname, "../../..")] }).css;
const css = [sheet("../../element/ui/ui.scss"), sheet("../memory-editor/memory-editor.scss")].join("\n");
const TOKENS = `:root{--ui-height:22px;--ui-pad-x:8px;--ui-pad-y:3px;--ui-font-size:11px;--ui-gap:4px;--space-1:4px;--space-1-5:6px;--leading-tight:1.2}
body{margin:0;font:11px monospace}`;
const MEASURE = `
const out = {};
for (const row of document.querySelectorAll("[data-case]")) {
  const box = (e) => { const r = e.getBoundingClientRect(); return { left: r.left, right: r.right, height: r.height }; }; // perf:allow-layout-read — measured once in the test's own browser
  out[row.dataset.case] = { row: box(row), options: [...row.querySelectorAll(".ui-segmented-option")].map(box) };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;
const row = (name: string, width: number) =>
    `<div data-case="${name}" class="memory-editor-actions" style="width:${width}px"><div class="ui-segmented" role="radiogroup">` +
    `<button type="button" class="ui-segmented-option" role="radio" aria-checked="true">Every host on the network</button>` +
    `<button type="button" class="ui-segmented-option" role="radio" aria-checked="false">This machine only</button></div></div>`;

type Box = { left: number; right: number; height: number };
type Measured = { row: Box; options: Box[] };

describe.skipIf(!BROWSER)("the memory reach switch's layout", () => {
    it("wraps an option's words in a narrow row, and keeps one line each in a wide one", async () => {
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${row("narrow", 140)}${row("wide", 600)}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<Record<"narrow" | "wide", Measured>>(BROWSER!, html, { width: 800, height: 600 });

        for (const option of r.narrow.options) {
            expect(option.right).toBeLessThanOrEqual(r.narrow.row.right + 0.5);
        }
        expect(r.narrow.options[0].height).toBeGreaterThan(r.wide.options[0].height);
        expect(r.wide.options[0].height).toBe(r.wide.options[1].height);
    });
});
