// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Drone editor's words in a narrow pane and at 200% pane zoom, measured in a real browser: no word is broken
 * in the middle, and every label and choice can be read whole. A text box has its heading beside it, filled or not.
 * A box that cannot show its choice or its example has it in words beside it. At an ordinary width nothing extra shows.
 *
 * Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = [join(__dirname, "../../element/ui/ui.scss"), join(__dirname, "drone-view.scss")]
    .map((file) => sass.compile(file).css)
    .join("\n");

const TOKENS = `:root{
  --main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#444;--main-bg-color:#111;
  --placeholder-text-color:#999;--warning-text-color:#e0b000;--error-text-color:#eb755d;--tint-3:rgba(255,255,255,.08);
  --text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--text-md:14px;
  --space-0-5:2px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;--space-5:20px;
  --ui-font-size:12px;--ui-font-weight:500;--ui-pad-y:4px;--ui-pad-x:12px;--ui-gap:6px;--ui-height:26px;--ui-icon-size:12px;
  --leading-tight:1.2;--leading-normal:1.5;--radius-sm:0;
}
body{margin:0;background:#000;color:#ddd;font:13px monospace}
button,input,select{font:12px monospace}
.glyph{display:inline-block;width:1em;height:1em;flex:none}
.case{position:relative;overflow:hidden;margin:0 0 8px}`;

const KINDS = ["On a schedule", "Every", "Once", "By hand", "On an event"];
const LABELS = ["Cron expression", "Timeout (minutes)", "Run at most this many times", "Stop after this long (seconds)"];

/** A compact Field whose heading stays beside its control. */
const labelled = (label: string, control: string, mark = false) =>
    `<div class="ui-field ui-field--compact"><div class="ui-field-compact-anchor"><div class="ui-field-compact-row"><div class="ui-field-heading"><label class="ui-field-label">${label}</label></div><div class="ui-field-control">${control}</div>${mark ? '<button type="button" class="ui-field-info"></button>' : ""}</div></div></div>`;

/** A filled text box: its heading is beside it, and it takes no ghost text. */
const filled = (label: string, mark = false) => labelled(label, `<input class="ui-input" placeholder="" value="3600">`, mark);
const date = labelled("Run at", `<input class="ui-input" type="datetime-local" placeholder="" value="2026-12-30T21:45">`, true);

const select = (text: string) =>
    `<select class="ui-input"><option selected>${text}</option></select><span class="drone-whole${text.length > 14 ? " drone-whole--long" : ""}">${text}</span>`;

const example = (text: string) =>
    `<input class="ui-input" placeholder="${text}"><span class="drone-whole drone-whole--example">${text}</span>`;

const tile = ([name, kind]: string[]) =>
    `<div class="drone-trigger-tile"><button type="button" class="ui-button drone-trigger-tile-main"><i class="glyph drone-trigger-tile-icon"></i><span class="drone-trigger-tile-text"><span class="drone-trigger-tile-name">${name}</span><span class="drone-trigger-tile-kind">${kind}</span></span></button><div class="drone-trigger-tile-actions"><button type="button" class="ui-button">Run now</button><button type="button" class="ui-button">Delete</button></div></div>`;

const actions = ["Back to drones", "New", "From a template…", "Save", "Run"]
    .map((label) => `<button type="button" class="ui-button drone-btn">${label}</button>`)
    .join("");

const editor = `<div class="drone-when-editor">
${filled("Name")}
${labelled("Runs", `<div class="ui-segmented">${KINDS.map((k) => `<button type="button" class="ui-segmented-option">${k}</button>`).join("")}</div>`)}
${date}
<div class="drone-when-grid">${LABELS.map((label) => filled(label)).join("")}
${filled("Group", true)}
${labelled("If the last run is still going", select("Skip the new run"))}
${labelled("If a run was missed", select("Skip it"))}
${labelled("Run on host", example("This computer"), true)}
${labelled("Run on", example("os:linux"))}
</div>
<p class="drone-trigger-note">Saving or running the drone saves this trigger with it.</p>
<div class="drone-when-actions"><button type="button" class="ui-button">Save trigger</button></div></div>`;

const fireRow = `<div class="drone-trigger-agents"><span class="drone-trigger-name">Agents that may fire it</span><button type="button" class="ui-button drone-btn">Stop made-up-helper firing it</button><button type="button" class="ui-button drone-btn">Stop made-up-reviewer firing it</button>${select("Give it to an agent…")}</div>`;

const pane = (width: number, zoom: number) =>
    `<div class="case" id="w${width}-z${zoom}" style="width:${width}px;height:2600px"><div class="drone-pane"><div class="ui-tabbed-pane-panel drone-tab-panel" style="flex:1 1 auto;min-height:0"><div class="drone-section-pane"><div class="drone-drones-pane">
<header class="drone-bar" style="zoom:${zoom}"><input class="drone-bar-name" value="Nightly digest"><div class="drone-bar-actions">${actions}</div></header>
<div class="drone-stage"><section class="drone-trigger" style="zoom:${zoom}"><h3 class="drone-trigger-title">When to run</h3><div class="drone-trigger-tiles">${[
        ["Morning report", "On a schedule"],
        ["Watch the notes folder", "file change"],
    ]
        .map(tile)
        .join("")}</div>${editor}${fireRow}</section></div>
</div></div></div></div></div>`;

const CASES = [168, 280, 300, 760].flatMap((width) => [1, 2].map((zoom) => ({ width, zoom })));

const MEASURE = `
const ctx = document.createElement("canvas").getContext("2d");
const shown = (el) => el.getClientRects().length > 0 && el.getBoundingClientRect().width > 1;
const wide = (input, text) => { const cs = getComputedStyle(input); ctx.font = cs.fontSize + " " + cs.fontFamily; return ctx.measureText(text).width; };
// The room a box has for its text; a select keeps some of it for its arrow.
const room = (el) => { const cs = getComputedStyle(el); return el.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight) - (el.tagName === "SELECT" ? 14 : 0); };
const whole = (el) => shown(el) && el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 1;
const result = {};
for (const box of document.querySelectorAll(".case")) {
  const broken = [], unread = [], past = [], extra = [];
  const walk = document.createTreeWalker(box, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const el = n.parentElement;
    if (el.closest("select, .ui-field-label--sr") && !shown(el.closest(".ui-field-label--sr") ?? el)) continue;
    for (const m of n.data.matchAll(/[\\p{L}\\p{N}]+/gu)) {
      const r = document.createRange(); r.setStart(n, m.index); r.setEnd(n, m.index + m[0].length);
      const lines = new Set([...r.getClientRects()].filter((x) => x.width > 0).map((x) => Math.round(x.top)));
      if (lines.size > 1) broken.push(m[0]);
    }
  }
  // Each heading and its text box: on one line or the box under it, and the box wide enough to use.
  const under = [], tight = [], alone = [], cut = [];
  for (const mark of box.querySelectorAll(".drone-when-editor .ui-field-info")) {
    const row = mark.closest(".ui-field-compact-row");
    const m = mark.getBoundingClientRect(), c = row.querySelector("input, select").getBoundingClientRect();
    if (row.closest(".drone-when-editor").offsetWidth > 7 * 16 && (m.bottom <= c.top || c.bottom <= m.top || m.left < c.right - 1)) alone.push(row.querySelector("label").textContent);
  }
  // A date box is whole at its own width: narrower, only the words under it can say the time.
  for (const input of box.querySelectorAll('.drone-when-editor input[type="datetime-local"]')) {
    const own = input.cloneNode(true);
    own.style.cssText = "width:auto;position:absolute;visibility:hidden";
    input.after(own);
    if (input.offsetWidth < own.offsetWidth - 1 && input.closest(".ui-field-control").offsetWidth > 16 * 13) cut.push(input.offsetWidth + " of " + own.offsetWidth);
    own.remove();
  }
  for (const input of box.querySelectorAll(".drone-when-editor input")) {
    const label = input.closest(".ui-field").querySelector("label");
    const l = label.getBoundingClientRect(), i = input.getBoundingClientRect();
    if (l.bottom <= i.top || i.bottom <= l.top) under.push(label.textContent);
    if (i.width / (input.currentCSSZoom ?? 1) < 40) tight.push(label.textContent);
  }
  for (const control of box.querySelectorAll("select, input[placeholder]")) {
    const said = control.nextElementSibling;
    if (!said?.classList.contains("drone-whole")) continue;
    const text = control.tagName === "SELECT" ? control.selectedOptions[0].textContent : control.placeholder;
    const inBox = wide(control, text) <= room(control);
    if (text && !inBox && !whole(said)) unread.push(text);
    if (shown(said)) extra.push(text);
  }
  for (const el of box.querySelectorAll(".ui-segmented-option, .drone-trigger-name, .drone-trigger-tile-kind, .ui-button, .ui-field-label:not(.ui-field-label--sr)")) {
    if (el.matches(".drone-trigger-tile-main")) continue;
    if (!whole(el)) unread.push(el.textContent);
  }
  const edge = box.getBoundingClientRect().right;
  for (const el of box.querySelectorAll("button, input, select, label, .drone-trigger-name, .drone-trigger-tile-kind, .drone-whole")) {
    if (shown(el) && el.getBoundingClientRect().right > edge + 1) past.push(el.textContent || el.placeholder || el.value);
  }
  // A word wider than its room runs over the frame around it while every box still measures whole.
  const words = document.createTreeWalker(box, NodeFilter.SHOW_TEXT);
  for (let n = words.nextNode(); n; n = words.nextNode()) {
    const frame = n.parentElement.closest(".ui-segmented-option, .ui-button, .drone-when-editor, .drone-trigger");
    if (!frame || n.parentElement.closest("select, .drone-trigger-tile-name") || !shown(n.parentElement)) continue;
    const cs = getComputedStyle(frame);
    const inner = frame.getBoundingClientRect().right - (parseFloat(cs.borderRightWidth) + parseFloat(cs.paddingRight)) * (frame.currentCSSZoom ?? 1);
    const r = document.createRange(); r.selectNodeContents(n);
    if ([...r.getClientRects()].some((x) => x.right > inner + 1)) past.push(n.data.trim());
  }
  result[box.id] = { broken, unread, past, extra, under, tight, alone, cut };
}
const out = document.createElement("pre"); out.id = "result"; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    broken: string[];
    unread: string[];
    past: string[];
    extra: string[];
    under: string[];
    tight: string[];
    alone: string[];
    cut: string[];
}

let measured: Record<string, Measured> = {};

if (BROWSER) beforeAll(async () => {
    const html = CASES.map((c) => pane(c.width, c.zoom)).join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${html}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 1100, height: 4200 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("Drone editor words in a narrow pane", () => {
    for (const { width, zoom } of CASES) {
        it(`breaks no word and shows every label and choice whole at ${width}px / ${zoom * 100}%`, () => {
            const m = measured[`w${width}-z${zoom}`];
            expect(m.broken).toEqual([]);
            expect(m.unread).toEqual([]);
            expect(m.past).toEqual([]);
            expect(m.tight).toEqual([]);
            expect(m.alone).toEqual([]);
            expect(m.cut).toEqual([]);
        });
    }

    // The date box is the one that may drop under its heading: it needs a date's and a time's width.
    it.each([280, 300, 760])("keeps every heading on one line with its box at %ipx", (width) => {
        expect(measured[`w${width}-z1`].under.filter((label) => label !== "Run at")).toEqual([]);
    });

    it("adds nothing beside the boxes at an ordinary width", () => {
        expect(measured["w760-z1"].extra).toEqual([]);
    });
});
