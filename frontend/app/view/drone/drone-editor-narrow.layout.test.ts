// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Drone editor in a narrow pane, measured in a real browser. At 200% the bar and the trigger
 * strip are CSS-zoomed and wrap, and the stage used to be overflow: hidden with no floor, so the
 * strip and the canvas were cut off with no way to scroll to them. The editor scrolls and the
 * stage grows with the strip, so the editor pane is the only scroller. The strip is not
 * height-capped; its starts are tiles in a grid that wraps to the pane's width. A pane of
 * 370px and up at 100% fits the whole strip and the canvas without scrolling.
 *
 * Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "drone-view.scss")).css;

const TOKENS = `:root{
  --main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#444;
  --main-bg-color:#111;--error-bg:#3a1d1d;--error-text-color:#eb755d;--warning-text-color:#e0b000;
  --success-text-color:#58c142;--hover-bg-color:#333;--tint-3:rgba(255,255,255,.08);
  --text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--text-md:14px;
  --font-sans:Arial,sans-serif;--font-mono:Consolas,monospace;--space-2:8px;--space-3:12px;--space-4:16px;--space-5:20px;
  --z-drone-banner:2;--z-drone-controls:3;--z-drone-run-panel:4;--z-over-badge:5;
}
body{margin:0;background:#000;color:#ddd;font:13px Arial,sans-serif}
button,input{font:12px Arial,sans-serif}
.case{position:relative;overflow:hidden;margin:0 0 8px}`;

const chips = ["Agent", "Ask", "API", "Message", "Task", "Wait", "Condition", "Note"]
    .map(
        (label) =>
            `<button type="button" class="ui-button drone-chip"><span class="drone-chip-emoji">◆</span><span class="drone-chip-label">${label}</span></button>`
    )
    .join("");

const actions = ["Drones", "New", "Templates", "Save", "Run"]
    .map((label) => `<button type="button" class="ui-button drone-btn">${label}</button>`)
    .join("");

const tile = ([name, glyph, kind]: string[]) =>
    `<div class="drone-trigger-tile"><button type="button" class="ui-button drone-trigger-tile-main"><i class="drone-trigger-tile-icon">${glyph}</i><span class="drone-trigger-tile-text"><span class="drone-trigger-tile-name">${name}</span><span class="drone-trigger-tile-kind">${kind}</span></span></button><div class="drone-trigger-tile-actions"><button type="button" class="ui-button">Run now</button><button type="button" class="ui-button">Pause</button><button type="button" class="ui-button">Edit</button><button type="button" class="ui-button">Delete</button></div></div>`;

const tiles = [
    ["Nightly digest", "◆", "file change"],
    ["Retry failed runs", "◆", "schedule"],
    ["Page the on-call", "◆", "webhook"],
    ["Archive old runs", "◆", "app event"],
]
    .map(tile)
    .join("");

// One saved trigger beside "By hand": the rest of the row is free for it.
const oneTrigger = tile(["One step then done", "◆", "On a schedule"]);

function editor(id: string, width: number, height: number, zoom: number, starts: string = tiles): string {
    return `<div class="case" id="${id}" style="width:${width}px;height:${height}px"><div class="drone-pane"><div class="ui-tabbed-pane-panel drone-tab-panel" style="flex:1 1 auto;min-height:0"><div class="drone-section-pane"><div class="drone-drones-pane" data-editor>
<header class="drone-bar" style="zoom:${zoom}"><input class="drone-bar-name" value="Nightly digest"><div class="drone-bar-types">${chips}</div><div class="drone-bar-actions">${actions}</div></header>
<div class="drone-stage"><section class="drone-trigger" style="zoom:${zoom}"><h3 class="drone-trigger-title">When to run</h3><div class="drone-trigger-tiles"><button type="button" class="ui-button drone-trigger-tile"><i class="drone-trigger-tile-icon">◆</i><span class="drone-trigger-tile-name">By hand</span><span class="drone-trigger-tile-kind">Run</span></button>${starts}</div><div class="drone-trigger-add"><button type="button" class="ui-button">Add trigger</button></div><div class="drone-trigger-agents"><span class="drone-trigger-name">Agents</span><select><option>Choose an agent</option></select><button type="button" class="ui-button drone-btn">Run</button></div></section><div class="drone-stage-body"><div class="drone-canvas-frame"><div class="drone-controls" style="zoom:${Math.min(zoom, 1.5)}"><div class="drone-layout-controls"><button type="button" class="ui-button drone-layout-btn">Auto</button><button type="button" class="ui-button drone-layout-btn">Manual</button><button type="button" class="ui-button drone-layout-btn">Tidy up</button></div><button type="button" class="ui-button ui-icon-button drone-ctrl">+</button><button type="button" class="ui-button ui-icon-button drone-ctrl">−</button><button type="button" class="ui-button ui-icon-button drone-ctrl">⤢</button></div><div class="drone-canvas"></div></div></div></div>
</div></div></div></div></div>`;
}

/** Pane sizes as the person sees them, then the pane zoom on the bar and the trigger strip. */
const CASES = [
    { id: "wide-100", width: 960, height: 720, zoom: 1, fit: true },
    { id: "w520-100", width: 520, height: 640, zoom: 1, fit: true },
    { id: "w370-100", width: 370, height: 640, zoom: 1, fit: true },
    { id: "n168-100", width: 168, height: 640, zoom: 1, fit: false },
    { id: "n260-100", width: 260, height: 640, zoom: 1, fit: false },
    { id: "n168-200", width: 168, height: 640, zoom: 2, fit: false },
    { id: "n260-200", width: 260, height: 640, zoom: 2, fit: false },
    { id: "short-200", width: 260, height: 400, zoom: 2, fit: false },
];

const ONE_TRIGGER_WIDTHS = [960, 520, 370];

// The trigger editor's spending-caps line in the thinnest pane (168 px at 200% zoom), in the app's monospace.
const NOTE_CASE = `<div class="note-case" style="width:168px;font-family:monospace"><div class="drone-pane"><section class="drone-trigger" style="zoom:2"><div class="drone-when-editor"><p class="drone-trigger-note">made-up-helper doesn't report what a run costs, so the spending caps can't stop it.</p></div></section></div></div>`;

const MEASURE = `
const reveal = (el) => {
  for (let i = 0; i < 4; i++) {
    for (let p = el.parentElement; p; p = p.parentElement) {
      const oy = getComputedStyle(p).overflowY;
      if (oy !== "auto" && oy !== "scroll") continue;
      const er = el.getBoundingClientRect();
      const pr = p.getBoundingClientRect();
      if (er.top < pr.top) p.scrollTop -= pr.top - er.top;
      else if (er.bottom > pr.bottom) p.scrollTop += er.bottom - pr.bottom;
    }
  }
};
// The pane is the scroller that has to reach the canvas. An inner stage scroller does not count:
// on macOS that scroller shrank to the stage floor and the rest stayed clipped.
const revealIn = (scroller, el) => {
  scroller.scrollTop = 0;
  for (let i = 0; i < 4; i++) {
    const er = el.getBoundingClientRect();
    const pr = scroller.getBoundingClientRect();
    if (er.top < pr.top) scroller.scrollTop -= pr.top - er.top;
    else if (er.bottom > pr.bottom) scroller.scrollTop += er.bottom - pr.bottom;
  }
};
const seen = (el) => {
  let r = el.getBoundingClientRect();
  let box = { left: r.left, right: r.right, top: r.top, bottom: r.bottom };
  for (let p = el.parentElement; p; p = p.parentElement) {
    const cs = getComputedStyle(p);
    if (cs.overflowX === "visible" && cs.overflowY === "visible") continue;
    const b = p.getBoundingClientRect();
    box = { left: Math.max(box.left, b.left), right: Math.min(box.right, b.right), top: Math.max(box.top, b.top), bottom: Math.min(box.bottom, b.bottom) };
  }
  return { width: Math.max(0, box.right - box.left), height: Math.max(0, box.bottom - box.top), fullH: r.height, fullW: r.width, right: r.right };
};
const result = {};
for (const pane of document.querySelectorAll(".case")) {
  const editor = pane.querySelector("[data-editor]");
  const stage = pane.querySelector(".drone-stage");
  const trigger = pane.querySelector(".drone-trigger");
  const canvas = pane.querySelector(".drone-canvas");
  const strip = pane.querySelector(".drone-controls");
  const last = trigger.querySelector("button:last-of-type");
  const kind = trigger.querySelector(".drone-trigger-tile-kind");
  const paneBox = pane.getBoundingClientRect();
  reveal(trigger);
  const triggerSeen = seen(trigger);
  reveal(last);
  const lastSeen = seen(last);
  reveal(canvas);
  const canvasSeen = seen(canvas);
  revealIn(editor, last);
  const editorLastSeen = seen(last);
  revealIn(editor, canvas);
  const editorCanvasSeen = seen(canvas);
  const cut = [...trigger.querySelectorAll(".drone-trigger-tile-name, .drone-trigger-tile-kind")].filter((e) => e.scrollWidth > e.clientWidth + 1 || e.scrollHeight > e.clientHeight + 1).map((e) => e.textContent);
  result[pane.id] = {
    cut,
    editorOverflow: getComputedStyle(editor).overflowY,
    stageOverflow: getComputedStyle(stage).overflowY,
    editorClientH: editor.clientHeight,
    editorSlack: editor.scrollHeight - editor.clientHeight,
    stageSlack: stage.scrollHeight - stage.clientHeight,
    triggerSlack: trigger.scrollHeight - trigger.clientHeight,
    triggerH: trigger.getBoundingClientRect().height,
    stageH: stage.getBoundingClientRect().height,
    canvasH: canvas.getBoundingClientRect().height,
    triggerSeen, lastSeen, canvasSeen, editorLastSeen, editorCanvasSeen,
    stripOut: Math.max(0, strip.getBoundingClientRect().right - paneBox.right, paneBox.left - strip.getBoundingClientRect().left, ...[...strip.querySelectorAll('button')].map((b) => b.getBoundingClientRect().right - paneBox.right)),
    stripBottom: strip.getBoundingClientRect().bottom,
    canvasTop: canvas.getBoundingClientRect().top,
    pastPane: Math.max(0, trigger.getBoundingClientRect().right - paneBox.right, canvas.getBoundingClientRect().right - paneBox.right, kind.getBoundingClientRect().right - paneBox.right),
  };
}
const note = document.querySelector(".note-case .drone-trigger-note");
const form = note.parentElement;
result.note = { pastForm: Math.max(note.scrollWidth - note.clientWidth, note.getBoundingClientRect().right - form.getBoundingClientRect().right, 0) };
const out = document.createElement("pre"); out.id = "result"; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Seen {
    width: number;
    height: number;
    fullH: number;
    fullW: number;
    right: number;
}
interface Measured {
    editorOverflow: string;
    stageOverflow: string;
    editorClientH: number;
    editorSlack: number;
    stageSlack: number;
    triggerSlack: number;
    triggerH: number;
    stageH: number;
    canvasH: number;
    triggerSeen: Seen;
    lastSeen: Seen;
    canvasSeen: Seen;
    editorLastSeen: Seen;
    editorCanvasSeen: Seen;
    stripOut: number;
    stripBottom: number;
    canvasTop: number;
    pastPane: number;
    cut: string[];
    pastForm: number;
}

let measured: Record<string, Measured> = {};

if (BROWSER) beforeAll(async () => {
    const html = [
        ...CASES.map((c) => editor(c.id, c.width, c.height, c.zoom)),
        ...ONE_TRIGGER_WIDTHS.map((width) => editor(`one-${width}`, width, 720, 1, oneTrigger)),
        NOTE_CASE,
    ].join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${html}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 1100, height: 4200 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("Drone editor in a narrow pane", () => {
    for (const c of CASES) {
        if (!c.fit) continue;
        it(`fits the whole trigger strip and the canvas without scrolling at ${c.width}px / 100%`, () => {
            const m = measured[c.id];
            expect(m.editorClientH, JSON.stringify(m)).toBeGreaterThan(400);
            expect(m.editorSlack, JSON.stringify(m)).toBeLessThanOrEqual(1);
            expect(m.stageSlack, JSON.stringify(m)).toBeLessThanOrEqual(1);
            expect(m.triggerSlack, JSON.stringify(m)).toBeLessThanOrEqual(1);
            expect(m.triggerSeen.height, JSON.stringify(m)).toBeGreaterThanOrEqual(m.triggerSeen.fullH - 2);
            expect(m.canvasSeen.height, JSON.stringify(m)).toBeGreaterThanOrEqual(m.canvasSeen.fullH - 2);
            expect(m.canvasH, JSON.stringify(m)).toBeGreaterThan(100);
            expect(m.pastPane, JSON.stringify(m)).toBeLessThanOrEqual(1);
        });
    }

    for (const width of ONE_TRIGGER_WIDTHS) {
        it(`shows a lone trigger's name and kind whole when the row has room (${width}px)`, () => {
            const m = measured[`one-${width}`];
            expect(m.cut, JSON.stringify(m)).toEqual([]);
            expect(m.pastPane, JSON.stringify(m)).toBeLessThanOrEqual(1);
        });
    }

    it("keeps the spending-caps line inside the trigger editor at 168px / 200%", () => {
        expect(measured.note.pastForm, JSON.stringify(measured.note)).toBeLessThanOrEqual(1);
    });

    for (const c of CASES) {
        if (c.fit) continue;
        it(`keeps the whole trigger and the canvas reachable at ${c.width}×${c.height}px / ${c.zoom * 100}%`, () => {
            const m = measured[c.id];
            expect(m.editorOverflow, JSON.stringify(m)).toBe("auto");
            expect(m.stageOverflow, JSON.stringify(m)).toBe("visible");
            expect(m.editorClientH, JSON.stringify(m)).toBeGreaterThan(100);
            expect(m.stageSlack, JSON.stringify(m)).toBeLessThanOrEqual(1);
            // The stage box includes the strip and the canvas. A 12rem floor alone clips both.
            expect(m.stageH, JSON.stringify(m)).toBeGreaterThanOrEqual(m.triggerH + m.canvasH - 4);
            expect(m.triggerSlack, JSON.stringify(m)).toBeLessThanOrEqual(1);
            expect(m.triggerH, JSON.stringify(m)).toBeGreaterThan(56);
            // The strip's height comes out of the editor's scroll, never out of the canvas: its floor holds at pane zoom 2.
            expect(m.canvasH, JSON.stringify(m)).toBeGreaterThanOrEqual(120);
            expect(m.stripOut, JSON.stringify(m)).toBeLessThanOrEqual(1);
            expect(m.stripBottom, JSON.stringify(m)).toBeLessThanOrEqual(m.canvasTop + 1);
            expect(m.editorLastSeen.height, JSON.stringify(m)).toBeGreaterThanOrEqual(m.editorLastSeen.fullH - 2);
            expect(m.editorCanvasSeen.height, JSON.stringify(m)).toBeGreaterThanOrEqual(m.canvasH - 2);
            expect(m.pastPane, JSON.stringify(m)).toBeLessThanOrEqual(1);
        });
    }
});
