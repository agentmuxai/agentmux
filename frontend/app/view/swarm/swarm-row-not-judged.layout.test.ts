// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A Fleet row whose Supervisor chip says "not judged" keeps that word when narrow, so it has the longest chip a row
 * can carry. Measured in a real browser with the font, sizes and button styles the app uses: nothing may run past the
 * row, the agent's name, seat badge and state words stay whole, the chip says its two words, and a row that does not
 * say "not judged" is left on one line. It skips, rather than fails, on a machine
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

/**
 * `plain`: a model chip. `marked`: a tag and an unread count. `seated`: those, a seat badge by the name and the longest
 * status word. `away`: in its place the longest state words a row has (the agent is out of quota) and their button.
 */
function row(kind: (typeof KINDS)[number], width: number): string {
    const name = kind === "plain" ? "web-frontend" : "opener";
    const seat = kind === "seated" || kind === "away" ? `<span class="swarm-seat-slot">${tag("neutral", "swarm-seat-badge", "Tester \u00b7 made-up")}</span>` : "";
    const model = kind === "plain" ? tag("model-sonnet", "swarm-model-tag", `<span class="swarm-model-tag__text">Sonnet 5.5</span>`) : "";
    const marks =
        kind !== "plain"
            ? `<span class="ui-tag-anchor">${tag("neutral", "", "MuxAPI only")}</span><span class="messages-unread-chip"><span class="ui-pill ui-tone-accent">9</span></span>`
            : "";
    const state =
        kind === "away"
            ? `<span class="swarm-unavailable-chip swarm-unavailable-chip--quota">${box("10px")}<span class="swarm-unavailable-label">Out of quota \u00b7 until Sun 7 PM</span></span><span class="ui-tooltip-anchor"><button class="ui-button ui-density-compact swarm-unavailable-check">${box("var(--ui-icon-size)")}<span class="swarm-unavailable-check-text">Check now</span></button></span>`
            : `<span class="swarm-status-chip swarm-status-chip--${kind === "seated" ? "question" : "idle"}">${box("6px")}<span class="swarm-status-label">${kind === "seated" ? "question" : "idle"}</span></span>`;
    return `<div class="pane" style="width:${width}px"><div class="swarm-tree" id="${kind}-${width}"><div class="swarm-agent-row">
<span class="swarm-agent-select-spacer"></span><span class="swarm-agent-expand-spacer"></span>
<span class="swarm-agent-icon">${box("16px")}</span>
<span class="swarm-row-chips"><span class="swarm-agent-label">${name}</span>${seat}${model}</span>
${marks}
<span class="swarm-ctx-size">392k</span><span class="swarm-last-active">3m ago</span>
${state}
<button class="ui-button ui-tone-accent ui-density-compact swarm-supervisor-chip swarm-supervisor-chip--steady swarm-supervisor-chip--not-judged">${box("var(--ui-icon-size)")}<span class="swarm-supervisor-mode">Steady</span><span class="swarm-supervisor-detail">not judged</span></button>
</div></div></div>`;
}

const KINDS = ["plain", "marked", "seated", "away"] as const;
// Above 240 px a row shows the chip at all. Look checks found it wrong up to 380 px, then the status word and the seat
// badge cut from there to past 460 px: from 380 to 720 px in steps, and 384 px where one of those was seen.
const STEPS = Array.from({ length: 18 }, (_, i) => 380 + i * 20);
const WIDTHS = [250, 270, 285, 300, 320, 340, 360, 370, 384, ...STEPS];
// From 720 px a row is back on one line. The out-of-quota row, with all the rest, needs about 880 px: below that it takes
// the second line, where one line would mean cutting its seat badge.
const WIDE = [720, 900];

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
  const cut = (el) => !!el && (!shown(el) || el.scrollWidth > el.clientWidth + 0.5);
  result[tree.id] = {
    past: +Math.max(0, ...[...r.querySelectorAll('*')].filter(shown).map((el) => el.getBoundingClientRect().right - right)).toFixed(1),
    nameCut: name.scrollWidth > name.clientWidth + 0.5,
    mode: shown(q('.swarm-supervisor-mode')),
    detail: shown(q('.swarm-supervisor-detail')),
    chipCut: chip.scrollWidth > chip.clientWidth + 0.5,
    statusCut: cut(q('.swarm-status-label') || q('.swarm-unavailable-label')),
    seatCut: cut(q('.swarm-seat-badge')),
    ownLine: chip.getBoundingClientRect().top >= name.getBoundingClientRect().bottom - 1,
  };
}
const other = document.querySelector('#judged .swarm-agent-row');
result.judgedWrap = getComputedStyle(other).flexWrap;
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    past: number;
    nameCut: boolean;
    mode: boolean;
    detail: boolean;
    chipCut: boolean;
    statusCut: boolean;
    seatCut: boolean;
    ownLine: boolean;
}

let measured: Record<string, Measured> & { font?: boolean; judgedWrap?: string } = {};

if (BROWSER) beforeAll(async () => {
    const judged = row("seated", 500).replace("seated-500", "judged").replace(" swarm-supervisor-chip--not-judged", "");
    const html = KINDS.flatMap((kind) => [...new Set([...WIDTHS, ...WIDE])].map((w) => row(kind, w))).join("") + judged;
    measured = await measureInBrowser(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${BASE}\n${css}</style>${html}<script>window.addEventListener("load",async()=>{${MEASURE}})</script>`,
        { width: 1000, height: 8000 }
    );
    if (process.env.SWARM_DEBUG) console.log("MEASURED " + JSON.stringify(measured));
}, 90_000);

describe.skipIf(!BROWSER)("A narrow Fleet row that says \"not judged\"", () => {
    it("is measured in the app's font", () => {
        expect(measured.font).toBe(true);
    });

    it("keeps everything inside the row, and the name, badge, status and chip whole", () => {
        const wrong: string[] = [];
        for (const kind of KINDS) {
            for (const w of WIDTHS) {
                const m = measured[`${kind}-${w}`];
                if (m.past > 0.5) wrong.push(`${kind}-${w}: ${m.past}px past the row`);
                if (m.nameCut) wrong.push(`${kind}-${w}: name cut`);
                if (m.statusCut) wrong.push(`${kind}-${w}: status word cut`);
                if (m.seatCut) wrong.push(`${kind}-${w}: seat badge cut`);
                if (!m.detail || m.chipCut) wrong.push(`${kind}-${w}: "not judged" not whole`);
                // At 320 px and below every chip drops its mode word.
                if (m.mode !== w > 320) wrong.push(`${kind}-${w}: mode word ${m.mode ? "shown" : "hidden"}`);
            }
        }
        expect(wrong).toEqual([]);
    });

    it("stays on one line in a wide pane", () => {
        for (const kind of KINDS) {
            for (const w of kind === "away" ? [900] : WIDE) {
                const m = measured[`${kind}-${w}`];
                expect(m.ownLine, `${kind} row at ${w}px`).toBe(false);
                expect(m.past).toBeLessThanOrEqual(0.5);
            }
        }
    });

    it("leaves a row that does not say it on one line", () => {
        expect(measured.judgedWrap).toBe("nowrap");
    });
});
