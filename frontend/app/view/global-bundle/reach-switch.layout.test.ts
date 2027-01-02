// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The memory's reach switch, measured in a real browser: in a pane narrower than "Every host on the network" the
 * option's words wrap inside the row instead of running past its edge. Skips with no browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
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
            expect(option.left).toBeGreaterThanOrEqual(r.narrow.row.left - 0.5);
        }
        // Stacked options share one left edge; the joined-border margin must not pull the wrapped option left.
        expect(Math.abs(r.narrow.options[1].left - r.narrow.options[0].left)).toBeLessThanOrEqual(0.5);
        expect(r.narrow.options[0].height).toBeGreaterThan(r.wide.options[0].height);
        expect(r.wide.options[0].height).toBe(r.wide.options[1].height);
    });
});

const detailCss = [
    sheet("../../element/ui/ui.scss"),
    sheet("../native-memory/native-memory-manager.scss"),
    sheet("../memory-editor/memory-editor.scss"),
    sheet("global-bundle.scss"),
].join("\n");
const detailTokens = `
:root{--ui-height:22px;--ui-pad-x:8px;--ui-pad-y:3px;--ui-font-size:11px;--ui-font-weight:400;--ui-gap:4px;--ui-icon-size:11px;
--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;--text-xs:11px;--text-sm:12px;--text-2xs:10px;
--leading-tight:1.2;--radius-sm:4px;--cursor-interactive:pointer;--ui-fg:#111;--ui-fg-hover:#000;--ui-line:#999;--ui-line-hover:#555;
--ui-bg:transparent;--ui-bg-hover:#eee;--ui-tone:transparent;--ui-tint-hover:0.1;--main-text-color:#111;--secondary-text-color:#555;
--border-color:#ccc;--panel-bg-color:#f4f4f4;--accent-color:#06f;--accent-bg-subtle:#eef;--duration-decorative-instant:0s;--ease-standard:linear}
body{margin:0;font:11px Consolas,monospace}`;
const backHeader = (width: number, zoom: number) =>
    `<div data-case="w${width}z${zoom}" style="width:${width}px"><div class="native-memory-manager-detail global-bundle-detail" style="zoom:${zoom}">` +
    `<div class="native-memory-manager-header"><button type="button" class="ui-button ui-tone-neutral ui-density-compact native-memory-manager-back">← All global memory</button>` +
    `<span class="native-memory-manager-crumbs"><span class="native-memory-manager-agent-name">Global Memory</span>` +
    `<span class="native-memory-manager-crumb-sep" aria-hidden="true">·</span>` +
    `<span class="native-memory-manager-filename global-bundle-crumb-name">An entry with a long name</span></span></div></div></div>`;
const BACK_MEASURE = `
const out = {};
for (const pane of document.querySelectorAll("[data-case]")) {
  const box = (el) => { const r = el.getBoundingClientRect(); return { left: r.left, right: r.right, width: r.width, scrollWidth: el.scrollWidth, clientWidth: el.clientWidth }; }; // perf:allow-layout-read — measured once in the test's own browser
  out[pane.dataset.case] = { pane: box(pane), header: box(pane.querySelector(".native-memory-manager-header")), button: box(pane.querySelector(".native-memory-manager-back")) };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

describe.skipIf(!BROWSER)("the global memory entry's back header at 200%", () => {
    it.each([240, 300])("keeps the back button inside a %ipx pane and its words whole", async (width) => {
        const html = `<!doctype html><meta charset="utf-8"><style>${detailTokens}\n${detailCss}</style>${backHeader(width, 2)}<script>window.addEventListener("load",()=>{${BACK_MEASURE}})</script>`;
        const r = await measureInBrowser<Record<string, { pane: { left: number; right: number }; header: { scrollWidth: number; clientWidth: number }; button: { left: number; right: number; scrollWidth: number; clientWidth: number } }>>(
            BROWSER!,
            html,
            { width: 800, height: 500 }
        );
        const m = r[`w${width}z2`];
        expect(m.button.left, JSON.stringify(m)).toBeGreaterThanOrEqual(m.pane.left - 0.5);
        expect(m.button.right, JSON.stringify(m)).toBeLessThanOrEqual(m.pane.right + 0.5);
        expect(m.button.scrollWidth, JSON.stringify(m)).toBeLessThanOrEqual(m.button.clientWidth + 0.5);
        expect(m.header.scrollWidth, JSON.stringify(m)).toBeLessThanOrEqual(m.header.clientWidth + 0.5);
    });
});
