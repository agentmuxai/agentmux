// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The tasks of an agent on another computer (docs/specs/SPEC_ATLAS_AGENT_MAP_2026_11_13.md §6.3), measured in a real
 * browser: a line that is text looks and sits like one that is a link, and in a narrow pane the hosts' key shows the whole of
 * why a computer's tasks aren't shown. Compiles the real `atlas.scss` and the kit's `ui.scss`. It skips, rather than fails, on
 * a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = [join(__dirname, "atlas.scss"), join(__dirname, "atlas-frames.scss"), join(__dirname, "../../element/ui/ui.scss")].map((f) => sass.compile(f).css).join("\n");

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#333;--main-bg-color:#222;
--kanban-stage-progress:#4a90d9;--text-2xs:10px;--text-xs:11px;--space-1:4px;--space-2:8px;--space-3:12px;--radius-sm:3px;--duration-quick:0s;
--ui-height:28px;--ui-pad-x:12px;--ui-pad-y:4px;--ui-gap:6px;--ui-font-size:13px;--ui-icon-size:12px;--ui-font-weight:500}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}`;

const line = (id: string, held: boolean, task: string) =>
    `<li id="${id}" class="atlas-node__task-line${held ? "" : " atlas-node__task-line--waiting"}"><span class="atlas-node__task-mark"></span>${task}</li>`;
const LINK = `<button type="button" class="ui-button ui-tone-quiet ui-button--link ui-button--opens atlas-node__task">#1 Water the plants</button>`;
const TEXT = `<span class="atlas-node__task">#1 Water the plants</span>`;
const NODE = `<div class="atlas-node atlas-node--tasks" style="position:relative;width:140px;height:120px"><ul class="atlas-node__tasks">${line("link", true, LINK)}${line("text", true, TEXT)}${line("link-waiting", false, LINK)}${line("text-waiting", false, TEXT)}</ul></div>`;

const DETAIL = "stable :29703 · LAN · Windows · stale · tasks not shown: update AgentMux on it";
const WIDTHS = [240, 400, 1000];
const key = (id: string, w: number, name: string) =>
    `<div style="width:${w}px"><ul class="atlas-legend" id="${id}"><li class="atlas-legend__host"><span class="atlas-legend__ring"></span>` +
    `<span class="atlas-legend__name">${name}</span><span class="atlas-legend__detail">${DETAIL}</span></li></ul></div>`;
const KEYS = WIDTHS.map((w) => key(`key-${w}`, w, "old-laptop")).join("") + key("long-name", 240, "the-computer-in-the-small-room-upstairs");

const MEASURE = `
const result = { lines: {}, keys: {} };
for (const li of document.querySelectorAll('.atlas-node__task-line')) {
  const task = li.querySelector('.atlas-node__task');
  const range = document.createRange(); range.selectNodeContents(task);
  const words = range.getBoundingClientRect(), box = li.getBoundingClientRect(), style = getComputedStyle(task);
  // Where the underline ends (its offset under the baseline, and 1 px for the line), and where the box cuts what is in it.
  const mark = task.appendChild(document.createElement('span')); mark.style.cssText = 'display:inline-block;width:0;height:0';
  const underlineEnds = mark.getBoundingClientRect().bottom + parseFloat(style.textUnderlineOffset) + 1; mark.remove();
  const cutAt = task.getBoundingClientRect().top + task.clientTop + task.clientHeight;
  result.lines[li.id] = { color: getComputedStyle(task).color, weight: getComputedStyle(task).fontWeight, left: words.left - box.left, top: words.top - box.top, height: box.height, underlined: style.textDecorationLine === "underline", underlineRoom: cutAt - underlineEnds };
}
for (const key of document.querySelectorAll('.atlas-legend')) {
  const detail = key.querySelector('.atlas-legend__detail'), name = key.querySelector('.atlas-legend__name');
  const range = document.createRange(); range.selectNodeContents(detail);
  const shown = detail.getBoundingClientRect();
  result.keys[key.id] = {
    cut: detail.scrollWidth > detail.clientWidth + 1 || range.getBoundingClientRect().right > shown.right + 1,
    wide: key.scrollWidth - key.clientWidth,
    nameLines: Math.round(name.getBoundingClientRect().height / parseFloat(getComputedStyle(name).fontSize) / 1.2),
    height: key.getBoundingClientRect().height,
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    lines: Record<string, { color: string; weight: string; left: number; top: number; height: number; underlined: boolean; underlineRoom: number }>;
    keys: Record<string, { cut: boolean; wide: number; nameLines: number; height: number }>;
}

let measured: Measured;

if (BROWSER) beforeAll(async () => {
    measured = await measureInBrowser<Measured>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style><div class="atlas">${NODE}${KEYS}</div><script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 1100, height: 900 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("the tasks of an agent on another computer", () => {
    it("are in the colour and the place of a local task's line, held or waiting", () => {
        for (const kind of ["", "-waiting"]) {
            const [link, text] = [measured.lines[`link${kind}`], measured.lines[`text${kind}`]];
            expect([text.color, text.weight]).toEqual([link.color, link.weight]);
            expect(text.left).toBeCloseTo(link.left, 1);
            expect(text.top).toBeCloseTo(link.top, 1);
            expect(text.height).toBe(link.height);
        }
    });

    it("are told from a local task by its underline, which the line does not cut off", () => {
        for (const kind of ["", "-waiting"]) {
            const [link, text] = [measured.lines[`link${kind}`], measured.lines[`text${kind}`]];
            expect([link.underlined, text.underlined]).toEqual([true, false]);
            expect(link.underlineRoom).toBeGreaterThanOrEqual(0);
        }
    });

    it("say the whole of why they aren't shown in the hosts' key, in a narrow pane too", () => {
        for (const w of WIDTHS) {
            const key = measured.keys[`key-${w}`];
            expect([w, key.cut, key.wide, key.nameLines]).toEqual([w, false, 0, 1]);
        }
        // A name too long for the pane wraps itself, and nothing runs out sideways.
        expect([measured.keys["long-name"].cut, measured.keys["long-name"].wide]).toEqual([false, 0]);
        expect(measured.keys["key-1000"].height).toBeLessThan(measured.keys["key-240"].height);
    });
});
