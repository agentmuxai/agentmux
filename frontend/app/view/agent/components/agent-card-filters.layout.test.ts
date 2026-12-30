// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The New Agent filter chips (Free / Local / Installed) in a narrow picker at 200% zoom: a chip wider than the row
 * shrinks or wraps inside the content instead of making the picker scroll sideways. Real browser; skips without one.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "./layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = [
    sass.compile(join(__dirname, "../../../element/ui/tag.scss")).css,
    sass.compile(join(__dirname, "../styles/_picker.scss")).css,
    sass.compile(join(__dirname, "../styles/_responsive.scss")).css,
].join("\n");
const TOKENS = `:root{
  --main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#444;
  --main-bg-color:#111;--modal-bg-color:#1b1b1b;--success-color:#58c142;--success-edge:#3d8f2e;
  --tag-surface:#1b1b1b;--tint-1:#222;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;
  --font-sans:Consolas,monospace;--space-0-5:2px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;
  --radius-sm:0;--radius-full:999px;--leading-tight:1.2;--duration-decorative-base:0s;--ease-out:linear;
}
*{box-sizing:border-box}
body{margin:0;background:#000;color:#ddd;font:15px "Courier New",monospace}
.ui-tag > i{display:inline-block;width:1em;height:1em}`;

const chip = (label: string, count: number, icon = "") =>
    `<button type="button" class="ui-tag ui-tag--chip ui-tag--sm ui-tag--accent ui-filter-chip">` +
    `${icon ? `<i class="fa-solid fa-${icon}"></i>` : ""}${label}<span class="ui-filter-chip-count">${count}</span></button>`;
const pane = (width: number) =>
    `<div data-case="w${width}" style="width:${width}px"><div class="agent-pane" style="container-type:inline-size;container-name:agent-pane">` +
    `<div class="agent-view" style="zoom:2"><div class="agent-picker">` +
    `<div class="agent-card-filters"><div class="ui-filter-chips" role="group">` +
    chip("Free", 7, "gift") + chip("Local", 8, "house") + chip("Installed", 0) +
    `</div></div></div></div></div></div>`;

const MEASURE = `
const out = {};
for (const p of document.querySelectorAll("[data-case]")) {
  const picker = p.querySelector(".agent-picker");
  const cs = getComputedStyle(picker);
  const pr = picker.getBoundingClientRect();
  const contentRight = pr.right - parseFloat(cs.paddingRight) * 2;
  const chips = [...p.querySelectorAll(".ui-filter-chip")].map((el) => {
    const r = el.getBoundingClientRect();
    const range = document.createRange();
    const words = [...el.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE).flatMap((n) =>
      [...(n.textContent || "").matchAll(/\S+/g)].map((m) => {
        range.setStart(n, m.index);
        range.setEnd(n, m.index + m[0].length);
        return { word: m[0], broken: new Set([...range.getClientRects()].map((q) => Math.round(q.top))).size > 1 };
      })
    );
    return { text: el.textContent, right: r.right, pastContent: r.right - contentRight, words };
  });
  out[p.dataset.case] = { scrollWidth: picker.scrollWidth, clientWidth: picker.clientWidth, chips };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

describe.skipIf(!BROWSER)("the New Agent filter chips in a narrow picker at 200% zoom", () => {
    it.each([240, 300])("keep their labels whole inside the content at %ipx without scrolling the picker sideways", async (width) => {
        // A classic scrollbar takes 16 CSS px from the picker on Windows and Linux (the harness browser hides
        // scrollbars); the 240 px pane's content is then the 84 px that the real picker has at its narrowest.
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}\n[data-case] .agent-picker { width: calc(100% - 16px); }</style>${pane(width)}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<
            Record<string, { scrollWidth: number; clientWidth: number; chips: { text: string; right: number; pastContent: number; words: { word: string; broken: boolean }[] }[] }>
        >(BROWSER!, html, { width: 800, height: 900 });
        const m = r[`w${width}`];
        expect(m.chips.length, JSON.stringify(m)).toBe(3);
        for (const chip of m.chips) {
            expect(chip.pastContent, `w${width} ${chip.text}: ${JSON.stringify(m)}`).toBeLessThanOrEqual(1);
            for (const word of chip.words) {
                expect(word.broken, `w${width} word ${word.word} in ${chip.text}: ${JSON.stringify(m)}`).toBe(false);
            }
        }
        expect(m.scrollWidth, JSON.stringify(m)).toBeLessThanOrEqual(m.clientWidth + 0.5);
    });
});
