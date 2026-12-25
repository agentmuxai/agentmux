// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * `questionReadable` and `fitQuestion`, run in a real browser over the panel's real stylesheets and in each of the
 * two monospace fonts the app bundles for the pane. A 237 px wide, 362 px high pane with another card sharing the
 * request stack showed the panel's heading and buttons and no word of the question: there the card is drawn compact,
 * with the question first. Skips where there is no usable browser (layout-browser.ts findBrowser).
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "./layout-browser";
import { fitQuestion, questionReadable } from "./question-panel-readable";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const APP = join(__dirname, "../../..");
const css = [
    join(__dirname, "AgentQuestionPanel.scss"),
    join(__dirname, "../pane-requests/pane-requests.scss"),
    join(APP, "element/ui/prompt-frame.scss"),
    join(APP, "element/ui/ui.scss"),
]
    .map((f) => sass.compile(f, { loadPaths: [APP] }).css)
    .join("\n");

const TOKENS = `:root{
  --main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#444;--modal-bg-color:#1c1c1c;
  --main-bg-color:#111;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--text-md:14px;--space-0-5:2px;
  --space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--radius-sm:0;--radius-md:0;--leading-tight:1.2;
  --ui-font-size:12px;--ui-pad-y:4px;--ui-pad-x:12px;--ui-gap:6px;--ui-height:26px;--z-over-content:1;
}
body{margin:0;font:13px Arial,sans-serif}
*::-webkit-scrollbar{width:7px;height:7px}
.view{font-size:15px;line-height:1.35}`;

/** The pane's monospace family by default, and under the Omarchy skin (tailwindsetup.css, themes/omarchy/_skin.scss). */
const FONTS = [
    { key: "hack", family: "Hack", file: "hacknerdmono" },
    { key: "jetbrains", family: "JetBrains Mono NL", file: "jetbrainsmononl" },
];

const face = (family: string, file: string) => {
    const bytes = readFileSync(join(APP, "../../public/fonts", `${file}-regular.woff2`)).toString("base64");
    return `@font-face{font-family:"${family}";src:url(data:font/woff2;base64,${bytes}) format("woff2")}`;
};
const FACES = FONTS.map(
    (f) => face(f.family, f.file) + `.view.${f.key},.view.${f.key} button,.view.${f.key} input{font-family:"${f.family}"}`
).join("\n");

interface Case {
    id: string;
    width: number;
    height: number;
    /** Height of another card sharing the request stack, 0 for none. */
    beside: number;
    hidden?: boolean;
    scroll?: boolean;
}

const CASES: Case[] = [
    // 115 px of another card leaves the question card about the 100 px it gets beside a countdown card.
    { id: "squeezed", width: 237, height: 362, beside: 115 },
    { id: "tall", width: 237, height: 744, beside: 0 },
    { id: "wide", width: 700, height: 744, beside: 0 },
    { id: "squeezed-hidden", width: 237, height: 362, beside: 115, hidden: true },
    { id: "scrolled-away", width: 237, height: 744, beside: 420, scroll: true },
];

const option = (label: string, recommended = false) =>
    `<label class="agent-question-panel-option${recommended ? " agent-question-panel-option--recommended" : ""}"><input type="radio"><span class="agent-question-panel-option-body"><span class="agent-question-panel-option-label">${label}</span><span class="agent-question-panel-option-desc">One column, answers under the options.</span></span></label>`;

const button = (kind: string, label: string) =>
    `<button class="ui-button agent-question-panel-btn agent-question-panel-btn--${kind}">${label}</button>`;

const pane = (font: string, c: Case) =>
    `<div class="view ${font}" id="${font}-${c.id}" style="width:${c.width}px;height:${c.height}px;display:flex;flex-direction:column;overflow:hidden;container-type:inline-size;container-name:agent-pane;${c.hidden ? "visibility:hidden" : ""}">
<div style="flex:1 1 auto;min-height:0"></div>
<div class="agent-request-stack">
<div class="agent-question-panel" data-prompt-class="question" role="group">
<div class="prompt-frame__head"><span class="prompt-frame__label">Question</span></div>
<div class="agent-question-panel-header"><span class="agent-question-panel-title">The agent is asking</span><span class="agent-question-panel-countdown">Auto-selects recommended in 28s</span></div>
<div class="agent-question-panel-scroll"><fieldset class="agent-question-panel-q"><legend class="agent-question-panel-q-prompt"><span class="ui-tag">Channel</span>Which release channel should the made-up docs preview go to?</legend>
<div class="agent-question-panel-options">${option("Stable")}${option("Preview (Recommended)", true)}${option("Nightly")}${option("Beta")}${option("None")}</div></fieldset></div>
<div class="agent-question-panel-actions">${button("cancel", "Cancel")}${button("recommended", "Accept Recommended")}${button("submit", "Submit")}</div>
</div>
${c.beside ? `<div style="flex:0 0 ${c.beside}px"></div>` : ""}
</div>
<div style="flex:none;height:138px"></div></div>`;

const MEASURE = `
const questionReadable = ${questionReadable.toString()};
const fitQuestion = ${fitQuestion.toString()};
const result = {};
for (const view of document.querySelectorAll('.view')) {
  const panel = view.querySelector('.agent-question-panel');
  const scroll = view.id.endsWith('scrolled-away');
  let readable = fitQuestion(panel);
  if (scroll) { panel.scrollTop = panel.scrollHeight; readable = fitQuestion(panel); }
  const top = (el) => el.getBoundingClientRect().top;
  const prompt = panel.querySelector('.agent-question-panel-q-prompt');
  const actions = panel.querySelector('.agent-question-panel-actions');
  const buttons = [...actions.querySelectorAll('button')];
  const words = [...prompt.childNodes].find((n) => n.nodeType === 3);
  const range = document.createRange();
  range.selectNodeContents(words);
  const line = range.getClientRects()[0];
  const shown = (sel) => getComputedStyle(panel.querySelector(sel)).display !== 'none';
  result[view.id] = {
    readable,
    short: panel.hasAttribute('data-short'),
    font: document.fonts.check('15px "' + (view.classList.contains('hack') ? 'Hack' : 'JetBrains Mono NL') + '"'),
    // How far the question's first line is below the panel's top, and above the pinned answers.
    lineBelowTop: line ? line.top - top(panel) : null,
    lineAboveActions: line ? top(actions) - line.bottom : null,
    heading: shown('.prompt-frame__head'),
    rows: new Set(buttons.map((b) => Math.round(top(b)))).size,
    overflowing: buttons.filter((b) => b.scrollWidth > b.clientWidth + 1).length,
    sideways: panel.scrollWidth - panel.clientWidth,
    recommendedFirst: top(panel.querySelector('.agent-question-panel-option--recommended')) <= top(panel.querySelector('.agent-question-panel-option')),
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    readable: boolean;
    short: boolean;
    font: boolean;
    lineBelowTop: number;
    lineAboveActions: number;
    heading: boolean;
    rows: number;
    overflowing: number;
    sideways: number;
    recommendedFirst: boolean;
}

let measured: Record<string, Measured> = {};

if (BROWSER)
    beforeAll(async () => {
        const html = FONTS.flatMap((f) => CASES.map((c) => pane(f.key, c))).join("");
        const load = FONTS.map((f) => `document.fonts.load('15px "${f.family}"')`).join(",");
        measured = await measureInBrowser<Record<string, Measured>>(
            BROWSER,
            `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${FACES}\n${css}</style>${html}<script>window.addEventListener("load",()=>{Promise.all([${load}]).then(()=>{${MEASURE}})})</script>`,
            { width: 800, height: 5200 }
        );
    }, 90_000);

describe.skipIf(!BROWSER)("a question card in a small pane", () => {
    for (const { key, family } of FONTS) {
        describe(family, () => {
            const at = (id: string) => measured[`${key}-${id}`];
            const seen = (id: string) => JSON.stringify(at(id));

            it("is measured in the font the app ships", () => {
                expect(at("squeezed").font, seen("squeezed")).toBe(true);
            });

            it("at 237x362 beside another card, is compact and shows the question's first line", () => {
                const m = at("squeezed");
                expect(m.short, seen("squeezed")).toBe(true);
                expect(m.heading, seen("squeezed")).toBe(false);
                expect(m.lineBelowTop, seen("squeezed")).toBeGreaterThanOrEqual(0);
                expect(m.lineAboveActions, seen("squeezed")).toBeGreaterThanOrEqual(0);
            });

            it("puts the answers on one row there, each whole, and the recommended option first", () => {
                const m = at("squeezed");
                expect([m.rows, m.overflowing], seen("squeezed")).toEqual([1, 0]);
                expect(m.sideways, seen("squeezed")).toBeLessThanOrEqual(1);
                expect(m.recommendedFirst, seen("squeezed")).toBe(true);
            });

            it("still can't show the recommended option there, so the pick waits for someone who is here", () => {
                expect(at("squeezed").readable, seen("squeezed")).toBe(false);
            });

            it("keeps the full card, readable, where there is room", () => {
                for (const id of ["tall", "wide"]) {
                    expect([at(id).short, at(id).readable, at(id).heading], seen(id)).toEqual([false, true, true]);
                }
            });

            it("counts a panel that isn't on screen as readable: it is answered on time", () => {
                expect([at("squeezed-hidden").readable, at("squeezed-hidden").short], seen("squeezed-hidden")).toEqual([true, false]);
            });

            it("is not readable once the question is scrolled away", () => {
                expect(at("scrolled-away").readable, seen("scrolled-away")).toBe(false);
            });
        });
    }
});
