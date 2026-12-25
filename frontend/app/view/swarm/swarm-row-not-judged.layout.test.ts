// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A Fleet row whose Supervisor chip says "not judged" keeps that word when narrow, so it has the longest chip a narrow
 * row can carry. Measured in a real browser with the font, sizes and button styles the app uses: nothing may run past
 * the row, the agent's name stays whole, and the chip says its two words. It skips, rather than fails, on a machine
 * with no usable browser (layout-browser.ts findBrowser).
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

/** `plain`: a model chip, what it used and when it spoke. `marked`: also a tag and an unread count. */
function row(kind: "plain" | "marked", width: number): string {
    const name = kind === "plain" ? "web-frontend" : "opener";
    const model = kind === "plain" ? tag("model-sonnet", "swarm-model-tag", `<span class="swarm-model-tag__text">Sonnet 5.5</span>`) : "";
    const marks =
        kind === "marked"
            ? `<span class="ui-tag-anchor">${tag("neutral", "", "MuxAPI only")}</span><span class="messages-unread-chip"><span class="ui-pill ui-tone-accent">9</span></span>`
            : "";
    return `<div class="pane" style="width:${width}px"><div class="swarm-tree" id="${kind}-${width}"><div class="swarm-agent-row">
<span class="swarm-agent-select-spacer"></span><span class="swarm-agent-expand-spacer"></span>
<span class="swarm-agent-icon">${box("16px")}</span>
<span class="swarm-row-chips"><span class="swarm-agent-label">${name}</span>${model}</span>
${marks}
<span class="swarm-ctx-size">392k</span><span class="swarm-last-active">3m ago</span>
<span class="swarm-status-chip swarm-status-chip--idle">${box("6px")}<span class="swarm-status-label">idle</span></span>
<button class="ui-button ui-tone-accent ui-density-compact swarm-supervisor-chip swarm-supervisor-chip--steady swarm-supervisor-chip--not-judged">${box("var(--ui-icon-size)")}<span class="swarm-supervisor-mode">Steady</span><span class="swarm-supervisor-detail">not judged</span></button>
</div></div></div>`;
}

const KINDS = ["plain", "marked"] as const;
// Above 240 px a row shows the chip at all; 380 px is past the widest pane a look check found it wrong in.
const WIDTHS = [250, 270, 285, 300, 320, 340, 360, 370, 380];
const WIDE = 720;

const MEASURE = `
await document.fonts.load('10px Hack'); await document.fonts.load('13px Hack'); await document.fonts.ready;
const result = { font: document.fonts.check('13px Hack') };
for (const tree of document.querySelectorAll('.swarm-tree')) {
  const r = tree.querySelector('.swarm-agent-row');
  const q = (cls) => r.querySelector(cls);
  const right = r.getBoundingClientRect().right;
  const name = q('.swarm-agent-label');
  const chip = q('.swarm-supervisor-chip');
  const shown = (el) => getComputedStyle(el).display !== 'none' && el.getBoundingClientRect().width > 0;
  result[tree.id] = {
    past: +Math.max(0, ...[...r.querySelectorAll('*')].filter(shown).map((el) => el.getBoundingClientRect().right - right)).toFixed(1),
    nameCut: name.scrollWidth > name.clientWidth + 0.5,
    mode: shown(q('.swarm-supervisor-mode')),
    detail: shown(q('.swarm-supervisor-detail')),
    chipCut: chip.scrollWidth > chip.clientWidth + 0.5,
    height: +r.getBoundingClientRect().height.toFixed(1),
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    past: number;
    nameCut: boolean;
    mode: boolean;
    detail: boolean;
    chipCut: boolean;
    height: number;
}

let measured: Record<string, Measured> & { font?: boolean } = {};

if (BROWSER) beforeAll(async () => {
    const html = KINDS.flatMap((kind) => [...WIDTHS, WIDE].map((w) => row(kind, w))).join("");
    measured = await measureInBrowser(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${BASE}\n${css}</style>${html}<script>window.addEventListener("load",async()=>{${MEASURE}})</script>`,
        { width: 800, height: 2000 }
    );
    if (process.env.SWARM_DEBUG) console.log("MEASURED " + JSON.stringify(measured));
}, 90_000);

describe.skipIf(!BROWSER)("A narrow Fleet row that says \"not judged\"", () => {
    it("is measured in the app's font", () => {
        expect(measured.font).toBe(true);
    });

    it("keeps everything inside the row, the name whole and the chip's words", () => {
        const wrong: string[] = [];
        for (const kind of KINDS) {
            for (const w of WIDTHS) {
                const m = measured[`${kind}-${w}`];
                if (m.past > 0.5) wrong.push(`${kind}-${w}: ${m.past}px past the row`);
                if (m.nameCut) wrong.push(`${kind}-${w}: name cut`);
                if (!m.detail || m.chipCut) wrong.push(`${kind}-${w}: "not judged" not whole`);
                // At 320 px and below every chip drops its mode word.
                if (m.mode !== w > 320) wrong.push(`${kind}-${w}: mode word ${m.mode ? "shown" : "hidden"}`);
            }
        }
        expect(wrong).toEqual([]);
    });

    it("stays on one line in a wide pane", () => {
        for (const kind of KINDS) {
            const m = measured[`${kind}-${WIDE}`];
            expect(m.height, `${kind} row at ${WIDE}px`).toBeCloseTo(36, 0);
            expect(m.past).toBeLessThanOrEqual(0.5);
        }
    });
});
