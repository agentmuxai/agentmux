// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The New Agent card's "Click to install" ribbon. On a wide card it stays one line.
 * On a narrow card the words wrap at spaces and stay inside the card, clear of the title
 * and the caption. 80px is a card narrower than the label. A 168px pane at 200% is the
 * case where a reserved line used to let a four-line ribbon cover the title.
 *
 * Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "./layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const tagCss = sass.compile(join(__dirname, "../../../element/ui/tag.scss")).css;
const pickerCss = sass.compile(join(__dirname, "../styles/_picker.scss")).css;

const TOKENS = `:root{
  --main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#444;
  --main-bg-color:#111;--modal-bg-color:#1b1b1b;--success-color:#58c142;--success-edge:#3d8f2e;
  --tag-surface:#1b1b1b;--tint-1:#222;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;
  --font-sans:Arial,sans-serif;--space-0-5:2px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;
  --radius-sm:0;--radius-full:999px;--leading-tight:1.2;--duration-decorative-base:0s;--ease-out:linear;
}
body{margin:0;background:#000;color:#ddd;font:13px "Segoe UI",sans-serif}
.ui-tag > i{display:inline-block;width:1em;height:1em}
.pane{box-sizing:border-box;padding:16px}`;

function card(id: string, width: number, narrow: boolean, chips: boolean, zoom = 1, action = true): string {
    const classes = ["agent-card"];
    if (action) classes.push("agent-card--has-action", "agent-card--needs-install");
    if (narrow) classes.push("agent-card--narrow");
    if (chips) classes.push("agent-card--has-tags");
    const tags = chips
        ? `<span class="ui-tag-list agent-card-tags"><span class="ui-tag ui-tag--neutral ui-tag--xs">Free</span><span class="ui-tag ui-tag--neutral ui-tag--xs">Local</span></span>`
        : "";
    const ribbon = action
        ? `<span class="ui-tag ui-tag--ribbon ui-tag--ok ui-tag--xs ui-tag--bottom-right"><i></i>Click to install</span>`
        : "";
    const body = `<div id="${id}" class="${classes.join(" ")}" style="width:100%">
<span class="agent-card-icon"></span>
<span class="agent-card-info"><span class="agent-card-title">Antigravity CLI</span><span class="agent-card-caption">Runs on this computer from your own sign-in.</span></span>
${ribbon}
${tags}
</div>`;
    if (zoom === 1) return `<div class="pane" style="width:${width}px">${body}</div>`;
    return `<div class="pane" style="width:${width}px"><div class="agent-view" style="zoom:${zoom}"><div class="agent-picker">${body}</div></div></div>`;
}

const MEASURE = `
const measure = (id) => {
  const card = document.getElementById(id);
  const ribbon = card.querySelector(".ui-tag--ribbon");
  const caption = card.querySelector(".agent-card-caption");
  const title = card.querySelector(".agent-card-title");
  const tags = card.querySelector(".agent-card-tags");
  const c = card.getBoundingClientRect();
  const cap = caption.getBoundingClientRect();
  const tit = title.getBoundingClientRect();
  let text = c;
  let r = c;
  let lineCount = 0;
  let whiteSpace = "";
  let overflowWrap = "";
  if (ribbon) {
    const textNode = Array.from(ribbon.childNodes).find((n) => n.nodeType === Node.TEXT_NODE);
    const range = document.createRange();
    range.selectNodeContents(textNode);
    text = range.getBoundingClientRect();
    r = ribbon.getBoundingClientRect();
    lineCount = range.getClientRects().length;
    const cs = getComputedStyle(ribbon);
    whiteSpace = cs.whiteSpace;
    overflowWrap = cs.overflowWrap;
  }
  const tagBox = tags ? tags.getBoundingClientRect() : null;
  const tagsShown = tags && getComputedStyle(tags).display !== "none";
  const chips = tagsShown ? Array.from(tags.querySelectorAll(".ui-tag")) : [];
  let chipPast = 0;
  for (const chip of chips) {
    const box = chip.getBoundingClientRect();
    chipPast = Math.max(chipPast, box.right - c.right, c.left - box.left);
    const node = Array.from(chip.childNodes).find((n) => n.nodeType === Node.TEXT_NODE);
    if (!node) continue;
    const chipRange = document.createRange();
    chipRange.selectNodeContents(node);
    const glyph = chipRange.getBoundingClientRect();
    chipPast = Math.max(chipPast, glyph.right - c.right, c.left - glyph.left);
  }
  return {
    whiteSpace,
    overflowWrap,
    pastRight: text.right - c.right,
    pastRibbon: text.right - r.right,
    pastLeft: c.left - text.left,
    boxPastLeft: c.left - r.left,
    boxPastRight: r.right - c.right,
    lineCount,
    overCaption: cap.bottom - r.top,
    overTitle: tit.bottom - r.top,
    overTags: tagBox ? tagBox.bottom - r.top : 0,
    chipPast,
    tagsDisplay: tags ? getComputedStyle(tags).display : "",
  };
};
const result = {
  wide: measure("wide"),
  pane250: measure("pane250"),
  tight: measure("tight"),
  chips: measure("chips"),
  chip168: measure("chip168"),
  chip200: measure("chip200"),
  chipBare: measure("chipBare"),
  zoomed: measure("zoomed"),
};
const out = document.createElement("pre");
out.id = "result";
out.textContent = JSON.stringify(result);
document.body.appendChild(out);
`;

interface Box {
    whiteSpace: string;
    overflowWrap: string;
    pastRight: number;
    pastRibbon: number;
    pastLeft: number;
    boxPastLeft: number;
    boxPastRight: number;
    lineCount: number;
    overCaption: number;
    overTitle: number;
    overTags: number;
    chipPast: number;
    tagsDisplay: string;
}

let measured: { wide: Box; pane250: Box; tight: Box; chips: Box; chip168: Box; chip200: Box; chipBare: Box; zoomed: Box };

beforeAll(async () => {
    if (!BROWSER) return;
    const html = [
        card("wide", 420, false, false),
        card("pane250", 250, true, false),
        card("tight", 80, true, false),
        card("chips", 80, true, true),
        card("chip168", 168, true, true, 2),
        card("chip200", 200, true, true, 2),
        card("chipBare", 168, true, true, 2, false),
    ].join("");
    const zoomed = card("zoomed", 168, true, false, 2);
    measured = await measureInBrowser(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${tagCss}\n${pickerCss}</style><div class="agent-view"><div class="agent-picker">${html}</div></div>${zoomed}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 900, height: 1400 }
    );
}, 90_000);

describe("the install ribbon on a New Agent card", () => {
    it("stays one line on a wide card, inside the card and clear of the caption", () => {
        if (!BROWSER) return;
        expect(measured.wide.whiteSpace).toBe("nowrap");
        expect(measured.wide.lineCount).toBe(1);
        expect(measured.wide.pastRight).toBeLessThanOrEqual(1);
        expect(measured.wide.pastLeft).toBeLessThanOrEqual(1);
        expect(measured.wide.overCaption).toBeLessThanOrEqual(1);
    });

    it("wraps inside a narrow card and a card narrower than the label, clear of the caption", () => {
        if (!BROWSER) return;
        for (const box of [measured.pane250, measured.tight, measured.zoomed]) {
            expect(box.whiteSpace).toBe("normal");
            expect(box.overflowWrap).toBe("normal");
            expect(box.pastRight).toBeLessThanOrEqual(1);
            expect(box.pastRibbon).toBeLessThanOrEqual(1);
            expect(box.pastLeft).toBeLessThanOrEqual(1);
            expect(box.boxPastLeft).toBeLessThanOrEqual(1);
            expect(box.boxPastRight).toBeLessThanOrEqual(1);
            expect(box.overCaption).toBeLessThanOrEqual(1);
            expect(box.overTitle).toBeLessThanOrEqual(1);
        }
        expect(measured.tight.lineCount).toBeGreaterThan(1);
        expect(measured.zoomed.lineCount).toBeGreaterThan(1);
    });

    it("stays clear of the chips on a narrow card", () => {
        if (!BROWSER) return;
        expect(measured.chips.pastRight).toBeLessThanOrEqual(1);
        expect(measured.chips.pastRibbon).toBeLessThanOrEqual(1);
        expect(measured.chips.pastLeft).toBeLessThanOrEqual(1);
        expect(measured.chips.overTags).toBeLessThanOrEqual(1);
        expect(measured.chips.chipPast).toBeLessThanOrEqual(1);
        expect(measured.chip200.tagsDisplay).not.toBe("none");
        expect(measured.chip200.chipPast).toBeLessThanOrEqual(1);
        expect(measured.chip200.overTags).toBeLessThanOrEqual(1);
        expect(measured.chip200.pastRight).toBeLessThanOrEqual(1);
        // 168px at 200% is too narrow for the word "Local". The chips are not shown.
        // The corner ribbon on a card this narrow is a separate change.
        for (const box of [measured.chip168, measured.chipBare]) {
            expect(box.tagsDisplay).toBe("none");
            expect(box.chipPast).toBeLessThanOrEqual(1);
        }
    });
});
