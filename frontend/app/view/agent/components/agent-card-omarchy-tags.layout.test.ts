// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Omarchy section under an agent pane at 200% zoom: a narrow card's "Omarchy default" and "Signed in · Max" chips
 * wrap inside the card instead of sticking out or making the picker scroll sideways. Measured in a real browser; skips
 * with no usable browser.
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
  --tag-surface:#1b1b1b;--tint-1:#222;--text-2xs:11px;--text-xs:11px;--text-sm:12px;--text-base:13px;
  --font-sans:Consolas,monospace;--space-0-5:2px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;
  --radius-sm:0;--radius-full:999px;--leading-tight:1.2;--duration-decorative-base:0s;--ease-out:linear;
}
*{box-sizing:border-box}
body{margin:0;background:#000;color:#ddd;font:13px "Segoe UI",sans-serif}
.ui-tag > i{display:inline-block;width:1em;height:1em}
.agent-card-icon{display:block;width:28px;height:28px}`;

const pane = (width: number) =>
    `<div data-case="w${width}" style="width:${width}px"><div class="agent-pane" style="container-type:inline-size;container-name:agent-pane">` +
    `<div class="agent-view" style="zoom:2"><div class="agent-picker">` +
    `<div class="agent-card agent-card--narrow agent-card--has-tags">` +
    `<span class="agent-card-icon"></span>` +
    `<span class="agent-card-info"><span class="agent-card-title">Claude Code</span><span class="agent-card-caption">Your Claude plan.</span></span>` +
    `<span class="ui-tag-list agent-card-tags">` +
    `<span class="ui-tag ui-tag--accent ui-tag--xs"><i></i>Omarchy default</span>` +
    `<span class="ui-tag ui-tag--ok ui-tag--xs"><i></i>Signed in · Max</span>` +
    `</span></div>` +
    `</div></div></div></div>`;

const MEASURE = `
const out = {};
for (const p of document.querySelectorAll("[data-case]")) {
  const picker = p.querySelector(".agent-picker");
  const card = p.querySelector(".agent-card");
  const c = card.getBoundingClientRect();
  const chips = [...card.querySelectorAll(".agent-card-tags .ui-tag")].map((chip) => {
    const box = chip.getBoundingClientRect();
    const text = Array.from(chip.childNodes).find((n) => n.nodeType === Node.TEXT_NODE);
    const range = document.createRange();
    if (text) range.selectNodeContents(text);
    const glyph = text ? range.getBoundingClientRect() : box;
    const words = text ? [...(text.textContent || "").matchAll(/\S+/g)].map((m) => {
      range.setStart(text, m.index);
      range.setEnd(text, m.index + m[0].length);
      const tops = [...range.getClientRects()].map((r) => Math.round(r.top));
      return { word: m[0], broken: new Set(tops).size > 1 };
    }) : [];
    return {
      text: chip.textContent,
      pastRight: Math.max(box.right - c.right, glyph.right - c.right),
      pastLeft: Math.max(c.left - box.left, c.left - glyph.left),
      words,
    };
  });
  out[p.dataset.case] = { scrollWidth: picker.scrollWidth, clientWidth: picker.clientWidth, chips };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

describe.skipIf(!BROWSER)("the Omarchy cards' chips in a narrow picker at 200% zoom", () => {
    it.each([240, 300])("wrap inside the card and keep the picker from scrolling sideways at %ipx", async (width) => {
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${pane(width)}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<
            Record<string, { scrollWidth: number; clientWidth: number; chips: { text: string; pastRight: number; pastLeft: number; words: { word: string; broken: boolean }[] }[] }>
        >(BROWSER!, html, { width: 800, height: 900 });
        const m = r[`w${width}`];
        expect(m.chips.length, JSON.stringify(m)).toBe(2);
        for (const chip of m.chips) {
            expect(chip.pastRight, `w${width} ${chip.text}: ${JSON.stringify(m)}`).toBeLessThanOrEqual(1);
            expect(chip.pastLeft, `w${width} ${chip.text}: ${JSON.stringify(m)}`).toBeLessThanOrEqual(1);
            for (const word of chip.words) {
                expect(word.broken, `w${width} ${word.word} in ${chip.text}: ${JSON.stringify(m)}`).toBe(false);
            }
        }
        expect(m.scrollWidth, JSON.stringify(m)).toBeLessThanOrEqual(m.clientWidth + 0.5);
    });
});
