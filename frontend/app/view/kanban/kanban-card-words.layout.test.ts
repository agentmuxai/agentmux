// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A card's text lines, measured in a real browser (kanban-card.tsx, kanban.scss): a word with nowhere to break, such as
 * a file's path in a question, wraps inside the card instead of running over its edge. Compiles the real `kanban.scss`.
 * It skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";

import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "kanban.scss")).css;

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#333;--main-bg-color:#222;
--font-sans:Arial,sans-serif;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--leading-tight:1.2;
--space-1:4px;--space-2:8px;--space-3:12px;--radius-full:999px;--radius-sm:3px;--duration-fast:0s;--duration-quick:0s}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}`;

const WIDTHS = [160, 260, 340];
const PATH = "C:/Users/someone/.agentmux/agents/a-worker-with-a-long-name/presentation/docs/specs/SPEC_PRESENTATION_MODE_2026_01_01.md";

/** The lines of a card that carry free text, as kanban-card.tsx builds them. */
const LINES: Record<string, string> = {
    reason: `<div class="kanban-card__reason"><i>!</i><span>asks: approve the spec at ${PATH}</span></div>`,
    note: `<div class="kanban-card__note">wrote ${PATH}</div>`,
    meta: `<div class="kanban-card__meta"><span class="kanban-card__repo">${PATH}</span></div>`,
};

/** The foot of a card with a long requester, beside the short age label. */
const foot = (w: number) =>
    `<div style="width:${w}px"><div class="kanban-card"><div class="kanban-card__foot"><span>from a requester with a rather long name, via another one</span><span class="kanban-card__age" id="age${w}">12m</span></div></div></div>`;

const card = (w: number, line: string) =>
    `<div style="width:${w}px"><div class="kanban-card" id="${line}${w}">${LINES[line]}</div></div>`;

const MEASURE = `
const result = {};
for (const w of ${JSON.stringify(WIDTHS)}) {
  for (const line of ${JSON.stringify(Object.keys(LINES))}) {
    const el = document.getElementById(line + w);
    const range = document.createRange(); range.selectNodeContents(el);
    result[line + w] = {
      right: el.getBoundingClientRect().right,
      textRight: Math.max(...[...range.getClientRects()].map((r) => r.right)),
    };
  }
}
for (const w of ${JSON.stringify(WIDTHS)}) {
  const range = document.createRange(); range.selectNodeContents(document.getElementById('age' + w));
  result['age' + w] = { right: 0, textRight: new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

let m: Record<string, { right: number; textRight: number }> = {};

if (BROWSER) beforeAll(async () => {
    const cards = WIDTHS.flatMap((w) => [...Object.keys(LINES).map((line) => card(w, line)), foot(w)]).join("");
    m = await measureInBrowser<typeof m>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${cards}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 900, height: 1200 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("A card's text lines", () => {
    it.each(Object.keys(LINES))("keeps a long word in the %s line inside the card", (line) => {
        for (const w of WIDTHS) expect(m[`${line}${w}`].textRight, `${w}px`).toBeLessThanOrEqual(m[`${line}${w}`].right + 1);
    });

    // The rule that lets a long word break reaches every line, so a short label beside one must say it stays whole.
    it("keeps the age on one line beside a long requester", () => {
        for (const w of WIDTHS) expect(m[`age${w}`].textRight, `${w}px: lines of the age`).toBe(1);
    });
});
