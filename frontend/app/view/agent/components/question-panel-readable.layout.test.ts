// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * `questionReadable`, run in a real browser over the panel's real stylesheets: a 237 px wide, 362 px high pane with
 * another card sharing the request stack shows the panel's heading and buttons but not the question, so nothing may
 * be picked there. Skips where there is no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "./layout-browser";
import { questionReadable } from "./question-panel-readable";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = [
    join(__dirname, "AgentQuestionPanel.scss"),
    join(__dirname, "../pane-requests/pane-requests.scss"),
    join(__dirname, "../../../element/ui/ui.scss"),
]
    .map((f) => sass.compile(f).css)
    .join("\n");

const TOKENS = `:root{
  --main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#444;--modal-bg-color:#1c1c1c;
  --main-bg-color:#111;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--space-1:4px;--space-1-5:6px;
  --space-2:8px;--space-3:12px;--radius-sm:0;--radius-md:0;--ui-font-size:12px;--ui-pad-y:4px;--ui-pad-x:12px;
  --ui-gap:6px;--ui-height:26px;--z-over-content:1;
}
body{margin:0;font:13px Arial,sans-serif}
.view{font-size:15px;line-height:1.35}
.view,.view button,.view input{font-family:Consolas,'DejaVu Sans Mono','Liberation Mono',monospace;letter-spacing:.055em}`;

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
    { id: "squeezed", width: 237, height: 362, beside: 150 },
    { id: "tall", width: 237, height: 744, beside: 0 },
    { id: "wide", width: 700, height: 744, beside: 0 },
    { id: "squeezed-hidden", width: 237, height: 362, beside: 150, hidden: true },
    { id: "scrolled-away", width: 237, height: 500, beside: 0, scroll: true },
];

const option = (label: string, recommended = false) =>
    `<label class="agent-question-panel-option${recommended ? " agent-question-panel-option--recommended" : ""}"><input type="radio"><span class="agent-question-panel-option-body"><span class="agent-question-panel-option-label">${label}</span><span class="agent-question-panel-option-desc">One column, answers under the options.</span></span></label>`;

const pane = (c: Case) =>
    `<div class="view" id="${c.id}" style="width:${c.width}px;height:${c.height}px;display:flex;flex-direction:column;overflow:hidden;container-type:inline-size;container-name:agent-pane;${c.hidden ? "visibility:hidden" : ""}">
<div style="flex:1 1 auto;min-height:0"></div>
<div class="agent-request-stack">
<div class="agent-question-panel" role="group">
<div class="agent-question-panel-header"><span class="agent-question-panel-title">The agent is asking</span></div>
<div class="agent-question-panel-scroll"><fieldset class="agent-question-panel-q"><legend class="agent-question-panel-q-prompt">Which release channel should the made-up docs preview go to?</legend>
<div class="agent-question-panel-options">${option("Preview (Recommended)", true)}${option("Stable")}${option("Nightly")}${option("Beta")}${option("None")}</div></fieldset></div>
<div class="agent-question-panel-actions"><button class="ui-button agent-question-panel-btn agent-question-panel-btn--cancel">Cancel</button><button class="ui-button agent-question-panel-btn agent-question-panel-btn--recommended">Accept Recommended</button><button class="ui-button agent-question-panel-btn agent-question-panel-btn--submit">Submit answer</button></div>
</div>
${c.beside ? `<div style="flex:0 0 ${c.beside}px"></div>` : ""}
</div>
<div style="flex:none;height:138px"></div></div>`;

const MEASURE = `
const result = {};
for (const c of ${JSON.stringify(CASES)}) {
  const panel = document.getElementById(c.id).querySelector('.agent-question-panel');
  if (c.scroll) panel.scrollTop = panel.scrollHeight;
  result[c.id] = (${questionReadable.toString()})(panel);
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

let readable: Record<string, boolean> = {};

if (BROWSER) beforeAll(async () => {
    readable = await measureInBrowser<Record<string, boolean>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${CASES.map(pane).join("")}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 800, height: 3000 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("whether a question can be read", () => {
    it("not at 237x362 with another card beside it", () => {
        expect(readable["squeezed"], JSON.stringify(readable)).toBe(false);
    });

    it("yes in a tall narrow pane and in a wide one", () => {
        expect([readable["tall"], readable["wide"]], JSON.stringify(readable)).toEqual([true, true]);
    });

    it("yes for a panel that isn't on screen: it is answered on time", () => {
        expect(readable["squeezed-hidden"], JSON.stringify(readable)).toBe(true);
    });

    it("not once the question is scrolled away", () => {
        expect(readable["scrolled-away"], JSON.stringify(readable)).toBe(false);
    });
});
