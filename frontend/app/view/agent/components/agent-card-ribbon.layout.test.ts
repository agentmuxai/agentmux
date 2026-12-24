// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The New Agent card's "Click to install" ribbon. On a wide card it stays one line.
 * On a narrow card the words wrap at spaces and stay inside the card, clear of the title
 * and the caption. A 200px pane at 200% still shows the words. A card narrower than
 * that (80px, and a 168px pane at 200%) shows the icon alone, and the box stays inside.
 * At that same 168px pane the word "Local" is wider than the card, so the chips are hidden.
 * A 200px pane still shows them, inside the card. A selection across the chips holds only
 * the words seen, not the description each chip carries for a screen reader.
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

function card(
    id: string,
    width: number,
    narrow: boolean,
    chips: boolean,
    zoom = 1,
    icon = false,
    action = true,
    height = 0,
): string {
    const classes = ["agent-card"];
    if (action) classes.push("agent-card--has-action", "agent-card--needs-install");
    if (narrow) classes.push("agent-card--narrow");
    if (chips) classes.push("agent-card--has-tags");
    if (icon) classes.push("agent-card--ribbon-icon");
    const tags = chips
        ? `<span class="ui-tag-list agent-card-tags"><span class="ui-tag ui-tag--neutral ui-tag--xs">Free</span><span class="ui-tag ui-tag--neutral ui-tag--xs">Local</span></span>`
        : "";
    const ribbon = !action
        ? ""
        : icon
          ? `<span class="ui-tag ui-tag--ribbon ui-tag--ok ui-tag--xs ui-tag--bottom-right" title="Click to install" aria-label="Click to install"><i></i></span>`
          : `<span class="ui-tag ui-tag--ribbon ui-tag--ok ui-tag--xs ui-tag--bottom-right"><i></i>Click to install</span>`;
    const body = `<div id="${id}" class="${classes.join(" ")}" style="width:100%${height ? `;height:${height}px` : ""}">
<span class="agent-card-icon"></span>
<span class="agent-card-info"><span class="agent-card-title">Antigravity CLI</span><span class="agent-card-caption">Runs on this computer from your own sign-in.</span></span>
${ribbon}
${tags}
</div>`;
    if (zoom === 1) return `<div class="pane" style="width:${width}px">${body}</div>`;
    return `<div class="pane" style="width:${width}px"><div class="agent-view" style="zoom:${zoom}"><div class="agent-picker">${body}</div></div></div>`;
}

/** A card whose chips carry their hidden description, as `Tag` draws them. */
function describedCard(): string {
    const chip = (word: string) =>
        `<div class="ui-tag-anchor"><span class="ui-tag ui-tag--neutral ui-tag--xs">${word}</span><span class="ui-tag-sr">Unseen words about ${word}</span></div>`;
    return `<div class="pane" style="width:420px"><div id="described" class="agent-card agent-card--has-tags" role="button">
<span class="agent-card-info"><span class="agent-card-title">Antigravity CLI</span></span>
<span class="ui-tag-list agent-card-tags">${chip("Free")}${chip("Local")}</span>
</div></div>`;
}

const MEASURE = `
const measure = (id) => {
  const card = document.getElementById(id);
  const ribbon = card.querySelector(".ui-tag--ribbon");
  const caption = card.querySelector(".agent-card-caption");
  const title = card.querySelector(".agent-card-title");
  const tags = card.querySelector(".agent-card-tags");
  const textNode = ribbon
    ? Array.from(ribbon.childNodes).find((n) => n.nodeType === Node.TEXT_NODE && n.textContent.trim())
    : null;
  const range = document.createRange();
  if (textNode) range.selectNodeContents(textNode);
  const text = textNode ? range.getBoundingClientRect() : null;
  const c = card.getBoundingClientRect();
  const cap = caption.getBoundingClientRect();
  const tit = title.getBoundingClientRect();
  const r = ribbon ? ribbon.getBoundingClientRect() : c;
  const tagBox = tags ? tags.getBoundingClientRect() : null;
  const cs = ribbon ? getComputedStyle(ribbon) : null;
  const csCard = getComputedStyle(card);
  const tagsShown = tags && getComputedStyle(tags).display !== "none";
  const chips = tagsShown ? Array.from(tags.querySelectorAll(".ui-tag")) : [];
  let chipPast = 0;
  let chipInk = 0;
  for (const chip of chips) {
    const box = chip.getBoundingClientRect();
    chipPast = Math.max(chipPast, box.right - c.right, c.left - box.left);
    const node = Array.from(chip.childNodes).find((n) => n.nodeType === Node.TEXT_NODE);
    if (!node) continue;
    const chipRange = document.createRange();
    chipRange.selectNodeContents(node);
    const glyph = chipRange.getBoundingClientRect();
    chipPast = Math.max(chipPast, glyph.right - c.right, c.left - glyph.left);
    chipInk = Math.max(chipInk, glyph.right - box.right, box.left - glyph.left);
  }
  return {
    hasText: !!textNode,
    whiteSpace: cs ? cs.whiteSpace : "",
    overflowWrap: cs ? cs.overflowWrap : "",
    pastRight: text ? text.right - c.right : 0,
    pastRibbon: text ? text.right - r.right : 0,
    pastLeft: text ? c.left - text.left : 0,
    boxPastLeft: c.left - r.left,
    boxPastRight: r.right - c.right,
    gapBottom: c.bottom - r.bottom,
    gapRight: c.right - r.right,
    lineCount: textNode ? range.getClientRects().length : 0,
    overCaption: cap.bottom - r.top,
    overTitle: tit.bottom - r.top,
    overTags: tagBox ? tagBox.bottom - r.top : 0,
    label: ribbon ? ribbon.getAttribute("aria-label") : null,
    contentWidth: card.clientWidth - parseFloat(csCard.paddingLeft) - parseFloat(csCard.paddingRight),
    chipPast,
    chipInk,
    tagsDisplay: tags ? getComputedStyle(tags).display : "",
  };
};
const result = {
  wide: measure("wide"),
  pane250: measure("pane250"),
  wrap: measure("wrap"),
  zoom250: measure("zoom250"),
  tight: measure("tight"),
  chips: measure("chips"),
  chip168: measure("chip168"),
  chip200: measure("chip200"),
  chipBare: measure("chipBare"),
  zoomed: measure("zoomed"),
  stretched: measure("stretched"),
};
const selection = window.getSelection();
selection.selectAllChildren(document.getElementById("described"));
result.selected = selection.toString();
selection.removeAllRanges();
const out = document.createElement("pre");
out.id = "result";
out.textContent = JSON.stringify(result);
document.body.appendChild(out);
`;

interface Box {
    hasText: boolean;
    whiteSpace: string;
    overflowWrap: string;
    pastRight: number;
    pastRibbon: number;
    pastLeft: number;
    boxPastLeft: number;
    boxPastRight: number;
    gapBottom: number;
    gapRight: number;
    lineCount: number;
    overCaption: number;
    overTitle: number;
    overTags: number;
    label: string | null;
    contentWidth: number;
    chipPast: number;
    chipInk: number;
    tagsDisplay: string;
}

let measured: {
    wide: Box;
    pane250: Box;
    wrap: Box;
    zoom250: Box;
    tight: Box;
    chips: Box;
    chip168: Box;
    chip200: Box;
    chipBare: Box;
    zoomed: Box;
    stretched: Box;
    selected: string;
};

beforeAll(async () => {
    if (!BROWSER) return;
    const html = [
        card("wide", 420, false, false),
        card("pane250", 250, true, false),
        card("wrap", 200, true, false, 2),
        card("zoom250", 250, true, false, 2),
        card("tight", 80, true, false, 1, true),
        card("chips", 80, true, true),
        card("chip168", 168, true, true, 2, true),
        card("chip200", 200, true, true, 2),
        card("chipBare", 168, true, true, 2, false, false),
        // A card in a grid row is as tall as the tallest one beside it.
        card("stretched", 250, true, false, 1, false, true, 300),
        describedCard(),
    ].join("");
    const zoomed = card("zoomed", 168, true, false, 2, true);
    measured = await measureInBrowser(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${tagCss}\n${pickerCss}</style><div class="agent-view"><div class="agent-picker">${html}</div></div>${zoomed}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 900, height: 1600 }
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

    it("wraps inside a narrow card, clear of the caption, with the words whole", () => {
        if (!BROWSER) return;
        for (const box of [measured.pane250, measured.wrap, measured.zoom250]) {
            expect(box.hasText).toBe(true);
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
        expect(measured.wrap.lineCount).toBeGreaterThan(1);
        // 44px sits between the 168px pane, where the word runs past, and the 200px pane, where it fits.
        expect(measured.zoomed.contentWidth).toBeLessThan(44);
        expect(measured.wrap.contentWidth).toBeGreaterThanOrEqual(44);
        expect(measured.zoom250.contentWidth).toBeGreaterThanOrEqual(44);
    });

    it("shows the icon alone on a card the words do not fit, inside the card", () => {
        if (!BROWSER) return;
        for (const box of [measured.tight, measured.zoomed]) {
            expect(box.hasText).toBe(false);
            expect(box.label).toBe("Click to install");
            expect(box.boxPastLeft).toBeLessThanOrEqual(1);
            expect(box.boxPastRight).toBeLessThanOrEqual(1);
            expect(box.overCaption).toBeLessThanOrEqual(1);
            expect(box.overTitle).toBeLessThanOrEqual(1);
        }
    });

    it("sits in the bottom corner of a narrow card without chips that is taller than it needs", () => {
        if (!BROWSER) return;
        expect(Math.abs(measured.stretched.gapBottom - measured.wide.gapBottom)).toBeLessThanOrEqual(1);
        expect(Math.abs(measured.stretched.gapRight - measured.wide.gapRight)).toBeLessThanOrEqual(1);
        // At its own height the ribbon keeps its distance from the caption.
        expect(-measured.pane250.overCaption).toBeGreaterThanOrEqual(15);
    });

    it("gives a selection across the chips only the words that are seen", () => {
        if (!BROWSER) return;
        for (const word of ["Antigravity CLI", "Free", "Local"]) expect(measured.selected).toContain(word);
        expect(measured.selected).not.toContain("Unseen words");
    });

    it("stays clear of the chips on a narrow card", () => {
        if (!BROWSER) return;
        expect(measured.chips.pastRight).toBeLessThanOrEqual(1);
        expect(measured.chips.pastRibbon).toBeLessThanOrEqual(1);
        expect(measured.chips.pastLeft).toBeLessThanOrEqual(1);
        expect(measured.chips.overTags).toBeLessThanOrEqual(1);
        expect(measured.chips.chipPast).toBeLessThanOrEqual(1);
        expect(measured.chip200.tagsDisplay).not.toBe("none");
        expect(measured.chip200.hasText).toBe(true);
        expect(measured.chip200.chipPast).toBeLessThanOrEqual(1);
        expect(measured.chip200.chipInk).toBeLessThanOrEqual(1);
        expect(measured.chip200.overTags).toBeLessThanOrEqual(1);
        expect(measured.chip200.pastRight).toBeLessThanOrEqual(1);
        expect(measured.chip200.boxPastLeft).toBeLessThanOrEqual(1);
        expect(measured.chip200.boxPastRight).toBeLessThanOrEqual(1);
        // 168px at 200% is too narrow for "Local" and for "Click to install".
        // The chips are hidden and the ribbon is the icon.
        expect(measured.chip168.tagsDisplay).toBe("none");
        expect(measured.chip168.chipPast).toBeLessThanOrEqual(1);
        expect(measured.chip168.hasText).toBe(false);
        expect(measured.chip168.label).toBe("Click to install");
        expect(measured.chip168.boxPastLeft).toBeLessThanOrEqual(1);
        expect(measured.chip168.boxPastRight).toBeLessThanOrEqual(1);
        expect(measured.chipBare.tagsDisplay).toBe("none");
        expect(measured.chipBare.chipPast).toBeLessThanOrEqual(1);
    });
});
