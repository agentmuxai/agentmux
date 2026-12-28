// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The account notice in a narrow pane, measured in a real browser: its buttons stay inside it with their words whole.
 *
 * This compiles the real strip and UI kit styles, lays the notice out the way `account-availability-strip.tsx` does,
 * and measures it at each width. It skips, rather than fails, on a machine with no usable browser
 * (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = [join(__dirname, "account-availability-strip.scss"), join(__dirname, "../../element/ui/ui.scss")]
    .map((f) => sass.compile(f).css)
    .join("\n");

// The sizes theme.scss gives the kit's compact controls.
const TOKENS = `:root{--warning-color:#e8a33d;--warning-text-color:#e8a33d;--secondary-text-color:#999;--main-text-color:#ddd;
--text-2xs:10px;--text-xs:11px;--text-sm:12px;--leading-tight:1.2;--space-1:2px;--space-1-5:3px;--space-2:4px;--space-3:6px;--radius-sm:3px}
.ui-density-compact{--ui-font-size:10px;--ui-pad-y:1px;--ui-pad-x:3px;--ui-gap:2px;--ui-height:18px;--ui-icon-size:10px}
*{box-sizing:border-box}
body{margin:0;background:#111;color:#ddd;font-size:13px}
.pane{margin:6px 0}
.fa-solid{display:inline-block;flex:none;width:1em;height:1em;background:#888}`;

const button = (words: string, icon = true) =>
    `<button type="button" class="ui-button ui-tone-attention ui-density-compact">${icon ? `<i class="fa-solid" aria-hidden="true"></i>` : ""}${words}</button>`;

const MOVE = "Move these agents to another signed-in account";
const ACTIONS: Record<string, string> = {
    move: button(MOVE),
    signin: button("Sign in again"),
    picker: `<span class="account-strip__picker"><select class="ui-input ui-density-compact"><option>spare.account@example.invalid (not checked yet)</option></select>${button("Move", false)}${button("Cancel", false)}</span>`,
};

/** A list width: 64 is a 128 px pane at 200% zoom, and 56 the same where a scrollbar takes room (Linux). */
const WIDTHS = [56, 64, 128, 150, 200, 280, 300, 340, 520];
// Verdana is as wide as the widest a Linux machine draws the words.
const FONTS = ["Arial, sans-serif", "Menlo, monospace", "Verdana, sans-serif"];

const row = (id: string, width: number, font: string, action: string) =>
    `<div class="pane" style="width:${width}px;font-family:${font}"><div class="account-strip" id="${id}"><div class="account-strip__row">
<span class="account-strip__line"><i class="fa-solid account-strip__icon"></i>Account juniper@example.invalid: out of quota until 4:56 PM · Juniper</span>${action}</div></div></div>`;

const MEASURE = `
const result = {};
for (const strip of document.querySelectorAll('.account-strip')) {
  const R = (el) => el.getBoundingClientRect();
  const s = R(strip);
  const controls = [...strip.querySelectorAll('button, select')];
  const first = strip.querySelector('button');
  // Each word of a button's label, and whether it sits on one line.
  const broken = [];
  for (const b of strip.querySelectorAll('button')) {
    for (const node of [...b.childNodes].filter((n) => n.nodeType === 3)) {
      for (const m of node.textContent.matchAll(/[^ -]+-?/g)) {
        const range = document.createRange(); range.setStart(node, m.index); range.setEnd(node, m.index + m[0].length);
        if (new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size > 1) broken.push(m[0]);
      }
    }
  }
  result[strip.id] = {
    past: +Math.max(0, ...controls.map((c) => Math.max(R(c).right - (s.right - 1), s.left + 1 - R(c).left))).toFixed(1),
    cut: controls.filter((c) => c.tagName === 'BUTTON' && c.scrollWidth > c.clientWidth + 0.5).map((c) => c.textContent),
    broken,
    height: first ? +R(first).height.toFixed(1) : 0,
    // How the picker's chosen account ends where it doesn't fit.
    pickerEnd: strip.querySelector('select') ? getComputedStyle(strip.querySelector('select')).textOverflow : null,
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    past: number;
    cut: string[];
    broken: string[];
    height: number;
    pickerEnd: string | null;
}

let measured: Record<string, Measured> = {};
const each = (check: (m: Measured, where: string, width: number) => void) => {
    FONTS.forEach((font, f) => Object.keys(ACTIONS).forEach((a) => WIDTHS.forEach((w) => check(measured[`${a}-${f}-${w}`], `${a} at ${w}px, ${font}`, w))));
};

if (BROWSER) beforeAll(async () => {
    const html = FONTS.flatMap((font, f) => Object.entries(ACTIONS).flatMap(([a, action]) => WIDTHS.map((w) => row(`${a}-${f}-${w}`, w, font, action)))).join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${html}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 1000, height: 4000 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("The account notice", () => {
    it("keeps its buttons inside it at every width, none of their words cut off", () => {
        each((m, where) => expect([m.past <= 0.5, m.cut], `${where}: ${JSON.stringify(m)}`).toEqual([true, []]));
    });

    it("wraps a button's words between words, never inside one, down to a 128 px pane at 200% zoom", () => {
        each((m, where) => expect(m.broken, where).toEqual([]));
    });

    it("ends a picked account that doesn't fit in an ellipsis", () => {
        each((m, where) => expect(m.pickerEnd ?? "ellipsis", where).toBe("ellipsis"));
    });

    it("keeps a button on one line where the notice is wide enough", () => {
        FONTS.forEach((_, f) => expect(measured[`move-${f}-520`].height).toBeLessThanOrEqual(19));
    });
});
