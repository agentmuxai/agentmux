// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Fleet list's section headings in the narrowest panes, measured in a real browser: none makes the list scroll
 * sideways, and none loses a word.
 *
 * This compiles the real Swarm and UI kit styles and lays each heading out the way its component does. It skips,
 * rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const UI = join(__dirname, "../../element/ui");
const css = [join(__dirname, "swarm-view.scss"), join(__dirname, "swarm-seats.scss"), join(UI, "tag.scss"), join(UI, "ui.scss")]
    .map((f) => sass.compile(f).css)
    .join("\n");

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#333;
--text-2xs:10px;--text-xs:11px;--text-sm:12px;--leading-tight:1.2;--space-1:2px;--space-1-5:3px;--space-2:4px;--radius-sm:3px}
.ui-density-compact{--ui-font-size:11px;--ui-pad-y:1px;--ui-pad-x:6px;--ui-gap:4px;--ui-height:20px;--ui-icon-size:10px}
*{box-sizing:border-box}
body{margin:0;background:#111;color:#ddd;font-size:13px}
.list{margin:6px 0;display:flex;flex-direction:column;overflow:auto}
.fa-solid{display:inline-block;flex:none;width:1em;height:1em;background:#888}`;

const tag = (words: string) => `<span class="ui-tag ui-tag--xs">${words}</span>`;
const origin = (name: string) =>
    `<div class="swarm-origin-heading"><span class="swarm-origin-heading__label">${name}</span><span class="swarm-origin-heading__count">12</span>${tag("LAN")}${tag("Windows")}</div>`;
const seat = (name: string) =>
    `<div class="swarm-seat-heading"><span class="swarm-seat-heading__label">${name}</span><span class="swarm-seat-heading__count">12</span></div>`;

const HEADINGS: Record<string, string> = {
    computer: origin("studio-mac"),
    "long-computer": origin("studio_workstation_in_the_back_room"),
    lead: seat("Rowan_Kensington_Assistant"),
    stopped: `<section class="swarm-stopped"><button type="button" class="ui-button ui-tone-quiet ui-density-compact swarm-stopped__heading"><i class="fa-solid" aria-hidden="true"></i>Stopped agents<span class="swarm-stopped__count">12</span></button></section>`,
    "no-pane": `<section class="swarm-stopped swarm-nopane"><div class="swarm-stopped__heading swarm-nopane__heading">Running with no pane<span class="swarm-stopped__count">12</span></div></section>`,
};

/** List widths: a 128 px pane leaves about 101 to 128 px of list. */
const WIDTHS = [101, 110, 119, 128, 200, 300];
const FONTS = ["Arial, sans-serif", "Menlo, monospace", "Verdana, sans-serif"];

const MEASURE = `
const result = {};
for (const list of document.querySelectorAll('.list')) {
  const R = (el) => el.getBoundingClientRect();
  const all = [...list.querySelectorAll('*')].filter((el) => R(el).width > 0);
  // How many lines each heading's number is drawn on.
  const countLines = [...list.querySelectorAll('[class$="__count"]')].map((el) => {
    const range = document.createRange(); range.selectNodeContents(el);
    return new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size;
  });
  result[list.id] = {
    countLines,
    sideways: list.scrollWidth - list.clientWidth,
    // Words an element of its own cuts off (the tags end in an ellipsis by design).
    cut: all.filter((el) => !el.classList.contains('ui-tag') && el.scrollWidth > el.clientWidth + 0.5 && getComputedStyle(el).display !== 'inline').map((el) => el.className),
    height: +R(list.querySelector('.swarm-stopped__heading') ?? list).height.toFixed(1),
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    countLines: number[];
    sideways: number;
    cut: string[];
    height: number;
}

let measured: Record<string, Measured> = {};

if (BROWSER) beforeAll(async () => {
    const html = FONTS.flatMap((font, f) =>
        Object.entries(HEADINGS).flatMap(([name, heading]) =>
            WIDTHS.map((w) => `<div class="list swarm-tree" id="${name}-${f}-${w}" style="width:${w}px;font-family:${font}">${heading}</div>`)
        )
    ).join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${html}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 1000, height: 3000 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("A Fleet section heading", () => {
    it("never makes the list scroll sideways, and loses no word, down to a 128 px pane", () => {
        FONTS.forEach((font, f) => Object.keys(HEADINGS).forEach((name) => WIDTHS.forEach((w) => {
            const m = measured[`${name}-${f}-${w}`];
            expect([m.sideways, m.cut], `${name} at ${w}px, ${font}: ${JSON.stringify(m)}`).toEqual([0, []]);
        })));
    });

    it("never breaks its number over two lines", () => {
        FONTS.forEach((font, f) => Object.keys(HEADINGS).forEach((name) => WIDTHS.forEach((w) => {
            const lines = measured[`${name}-${f}-${w}`].countLines;
            expect(lines.filter((n) => n !== 1), `${name} at ${w}px, ${font}: ${lines}`).toEqual([]);
        })));
    });

    it("stays on one line where the list is wide enough", () => {
        FONTS.forEach((_, f) => expect(measured[`stopped-${f}-300`].height, "stopped").toBeLessThanOrEqual(24));
    });
});
