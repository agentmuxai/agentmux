// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "not judged" is what a person has to read of a Supervisor mode that does nothing on an agent, and it makes the
 * longest words a row's Supervisor tag carries. Measured in a real browser with the font, sizes and button styles the
 * app uses: from the pane's narrowest up, nothing may run past the row, and the agent's name, seat badge and state
 * words stay whole. It skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const APP = join(__dirname, "../..");
const css = [
    join(APP, "theme.scss"),
    join(APP, "element/ui/ui.scss"),
    join(APP, "element/ui/tag.scss"),
    join(APP, "element/ui/pill.scss"),
    join(__dirname, "swarm-view.scss"),
    join(__dirname, "swarm-seats.scss"),
    join(__dirname, "swarm-tags.scss"),
]
    .map((f) => sass.compile(f).css)
    .join("\n");

// The default `--font-mono` (tailwindsetup.css), from the files the app ships (util/fontutil.ts).
const hack = (file: string, weight: number) => {
    const data = readFileSync(join(APP, "../../public/fonts", file)).toString("base64");
    return `@font-face{font-family:"Hack";font-weight:${weight};src:url(data:font/woff2;base64,${data}) format("woff2")}`;
};
const BASE = `${hack("hacknerdmono-regular.woff2", 400)}${hack("hacknerdmono-bold.woff2", 700)}
:root{--font-mono:"Hack",Consolas,Menlo,monospace}
*{box-sizing:border-box}
body{margin:0;font-family:var(--font-mono);font-size:var(--text-base)}
.pane{margin:6px 0}`;

const box = (size: string) => `<i style="display:inline-block;flex:none;width:${size};height:${size};background:#888"></i>`;
const tag = (tone: string, cls: string, text: string) => `<span class="ui-tag ui-tag--chip ui-tag--${tone} ui-tag--sm ${cls}">${text}</span>`;

/** `marked`: a tag and an unread count. `away`: the longest state words a row has and their button, and a seat badge. */
function row(kind: (typeof KINDS)[number], width: number): string {
    const seat = kind === "away" ? `<span class="swarm-seat-slot">${tag("neutral", "swarm-seat-badge", "Tester \u00b7 made-up")}</span>` : "";
    const state =
        kind === "away"
            ? `<span class="swarm-unavailable-chip swarm-unavailable-chip--quota">${box("10px")}<span class="swarm-unavailable-label">Out of quota \u00b7 until Sun 7 PM</span></span><span class="ui-tooltip-anchor"><button class="ui-button ui-density-compact swarm-unavailable-check">${box("var(--ui-icon-size)")}<span class="swarm-unavailable-check-text">Check now</span></button></span>`
            : `<span class="swarm-status-chip swarm-status-chip--question"><span class="swarm-status-word">${box("6px")}<span class="swarm-status-label">question</span></span></span>`;
    return `<div class="pane" style="width:${width}px"><div class="swarm-tree" id="${kind}-${width}"><div class="swarm-agent-row">
<span class="swarm-row-lead"><span class="swarm-row-lead__select"></span><span class="swarm-row-lead__supervisor"><button class="ui-button ui-tone-accent ui-density-compact swarm-supervisor-chip swarm-supervisor-chip--steady swarm-supervisor-chip--not-judged">${box("var(--ui-icon-size)")}</button></span><span class="swarm-row-lead__chevron"></span></span>
<div class="swarm-row-line"><span class="swarm-row-status">${state}</span><span class="swarm-row-identity"><span class="swarm-agent-icon">${box("16px")}</span><span class="swarm-agent-label">opener</span></span>${seat}${tag("neutral", "swarm-supervisor-words", `<span class="swarm-supervisor-mode">Steady</span> \u00b7 <span class="swarm-supervisor-detail">not judged</span>`)}<span class="ui-tag-anchor">${tag("neutral", "", "MuxAPI only")}</span><span class="messages-unread-chip"><span class="ui-pill ui-pill--accent">9</span></span><span class="swarm-ctx-size">392k context</span></div>
</div></div></div>`;
}

const KINDS = ["marked", "away"] as const;
const WIDTHS = [128, 160, 200, 240, 250, 270, 285, 300, 320, 340, 360, 384, 440, 520, 720, 900];

const MEASURE = `
await document.fonts.load('10px Hack'); await document.fonts.load('13px Hack'); await document.fonts.ready;
const result = { font: document.fonts.check('13px Hack') };
for (const tree of document.querySelectorAll('.swarm-tree')) {
  const r = tree.querySelector('.swarm-agent-row');
  const q = (cls) => r.querySelector(cls);
  const right = r.getBoundingClientRect().right;
  const shown = (el) => getComputedStyle(el).display !== 'none' && el.getBoundingClientRect().width > 0;
  // What is inside a tag is clipped by it, with its ellipsis.
  const cut = (el) => !!el && (!shown(el) || el.scrollWidth > el.clientWidth + 0.5);
  result[tree.id] = {
    past: +Math.max(0, ...[...r.querySelectorAll('*')].filter((el) => shown(el) && !el.parentElement.closest('.ui-tag')).map((el) => el.getBoundingClientRect().right - right)).toFixed(1),
    words: shown(q('.swarm-supervisor-detail')),
    wordsCut: cut(q('.swarm-supervisor-words')),
    statusCut: cut(q('.swarm-status-label')),
    seatCut: cut(q('.swarm-seat-badge')),
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    past: number;
    words: boolean;
    wordsCut: boolean;
    statusCut: boolean;
    seatCut: boolean;
}

let measured: Record<string, Measured> & { font?: boolean } = {};

if (BROWSER) beforeAll(async () => {
    const html = KINDS.flatMap((kind) => WIDTHS.map((w) => row(kind, w))).join("");
    measured = await measureInBrowser(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${BASE}\n${css}</style>${html}<script>window.addEventListener("load",async()=>{${MEASURE}})</script>`,
        { width: 1000, height: 8000 }
    );
    if (process.env.SWARM_DEBUG) console.log("MEASURED " + JSON.stringify(measured));
}, 90_000);

describe.skipIf(!BROWSER)("A Fleet row that says \"not judged\"", () => {
    it("is measured in the app's font", () => {
        expect(measured.font).toBe(true);
    });

    it("keeps everything inside the row, the state word and seat badge whole, and says the words", () => {
        const wrong: string[] = [];
        for (const kind of KINDS) {
            for (const w of WIDTHS) {
                const m = measured[`${kind}-${w}`];
                if (m.past > 0.5) wrong.push(`${kind}-${w}: ${m.past}px past the row`);
                if (m.statusCut) wrong.push(`${kind}-${w}: status word cut`);
                if (m.seatCut && w >= 240) wrong.push(`${kind}-${w}: seat badge cut`);
                if (!m.words || (m.wordsCut && w >= 285)) wrong.push(`${kind}-${w}: "not judged" not whole`);
            }
        }
        expect(wrong).toEqual([]);
    });
});
