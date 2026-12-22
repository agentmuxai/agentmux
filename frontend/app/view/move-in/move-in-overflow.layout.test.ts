// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * #50237: the Move in pane in a 360px split, at zoom 100% and 125%. The report's long inventory path used to
 * make the whole pane scroll sideways. jsdom has no layout, so this measures the
 * real compiled stylesheet in a headless browser at the reported size and zooms. It skips on a machine with
 * no usable browser (layout-browser.ts findBrowser).
 *
 * #50137: the same pane at 700px on macOS, where the inventory table itself measured wider than its panel
 * (111px past at zoom 100%, 334px at 150%) and the pane gained a sideways scrollbar. Cases below cover
 * 700px at zooms 100/125/150% and 430px at 125%, with a long unbroken tool label in the table.
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "move-in.scss")).css;

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--accent-fg-color:#082400;
--border-color:#333;--main-bg-color:#222;--panel-bg-color:#282828;--accent-line:#58c142;--accent-bg:#1d3317;--accent-bg-subtle:#182712;
--space-1:4px;--space-2:8px;--space-3:12px;--space-4:16px;--text-xs:11px;--text-sm:12px;--text-base:13px;--text-lg:15px;
--radius-sm:3px;--leading-tight:1.2;--ui-height:24px;--ui-pad-y:4px;--ui-pad-x:8px;--ui-font-size:12px;
--ui-font-weight:400;--ui-gap:6px;--ui-line:#333;--ui-bg:transparent;--ui-fg:#ddd}
body{margin:0;background:#111;color:#ddd;font:12px Arial,sans-serif}
.ui-button{box-sizing:border-box;min-height:var(--ui-height);padding:var(--ui-pad-y) var(--ui-pad-x);font:inherit;
font-size:var(--ui-font-size);font-weight:var(--ui-font-weight);line-height:var(--leading-tight);white-space:nowrap;
color:var(--ui-fg);background:var(--ui-bg);border:1px solid var(--ui-line);border-radius:var(--radius-sm);
cursor:pointer;display:inline-flex;align-items:center;gap:var(--ui-gap)}`;

// Chrome's headless shell measures `ch` against a zero-width box here, which collapses .move-in-panel's
// max-width: 90ch; the app's real content gives the panel its width. Pin it so the test measures the table
// and report path instead.
const PANEL_WIDTH = `.move-in-panel{max-width:none}`;

// Inventory from the reported macOS look check: one Aider row, and a synthetic 147-character report path
// (same length as the measured one, no real user, agent or host id). The table keeps its real markup and
// can break at the path's slashes, so the engine-independent proof that it wraps lives in
// move-in-summary.style.test.ts; this test covers the pane at the reported size and zoom.
const PANEL = `<div class="move-in-panel" aria-labelledby="move-in-inventory-title">
<h2 id="move-in-inventory-title">Inventory</h2>
<p class="move-in-total">51 sessions · 4.2 MB · 6 projects</p>
<p class="move-in-muted">2 duplicates, each stored once</p>
<div class="move-in-table-wrap">
<table class="move-in-table"><thead><tr>
<th scope="col">Tool</th><th scope="col">Sessions</th><th scope="col">Range</th><th scope="col">Size</th>
</tr></thead><tbody>
<tr><th scope="row">Aider</th><td>2</td><td>2026-12-04 – —</td><td>1.1 KB</td></tr>
<tr><th scope="row">AVeryLongUnbrokenToolNameWithoutAnySpaces0123456789</th><td>12345</td><td>2026-01-01 – 2026-12-31</td><td>12.3 MB</td></tr>
</tbody></table></div>
<p class="move-in-muted move-in-report">Report: /Users/agentxx/.agentmux/agents/demoo/agentmux/.dev-home/00000/dev/default/0000000000000000/data/move-in/0000000000000-00000/inventory.json</p>
<div class="move-in-actions"><button class="ui-button">Run it again</button></div>
</div>`;

const CASES = [
    { width: 360, zoom: 1 },
    { width: 360, zoom: 1.25 },
    { width: 700, zoom: 1 },
    { width: 700, zoom: 1.25 },
    { width: 700, zoom: 1.5 },
    { width: 430, zoom: 1.25 },
];
const MEASURE = `
const result = {};
for (const c of ${JSON.stringify(CASES)}) {
  const zoom = c.zoom;
  const root = document.getElementById('host-' + c.width + '-' + c.zoom).querySelector('.move-in');
  const panel = root.querySelector('.move-in-panel');
  const wrap = root.querySelector('.move-in-table-wrap');
  const report = root.querySelector('.move-in-report');
  const right = (el) => el.getBoundingClientRect().right;
  result[c.width + '@' + zoom] = {
    // The pane itself never grows sideways; its own scrollbar is the element's, not the page's.
    paneScroll: root.scrollWidth - root.clientWidth,
    panelOverflow: Math.max(0, right(panel) - right(root)),
    reportOverflow: Math.max(0, right(report) - right(root)),
    // The table wrapper is the one element allowed to scroll, and it must stay inside the panel.
    wrapOverflow: Math.max(0, right(wrap) - right(panel)),
    wrapClient: wrap.clientWidth,
    pageScroll: document.documentElement.scrollWidth - document.documentElement.clientWidth,
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    paneScroll: number;
    panelOverflow: number;
    reportOverflow: number;
    wrapOverflow: number;
    wrapClient: number;
    pageScroll: number;
}

let measured: Record<string, Measured> = {};

beforeAll(async () => {
    if (!BROWSER) return;
    const hosts = CASES.map(
        (c) => `<div id="host-${c.width}-${c.zoom}" style="width:${c.width}px"><div class="move-in" style="--pane-zoom:${c.zoom}">${PANEL}</div></div>`,
    ).join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}\n${PANEL_WIDTH}</style>${hosts}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 900, height: 1200 },
    );
}, 90_000);

describe.skipIf(!BROWSER)("the Move in pane at narrow widths and zooms", () => {
    it("keeps the report path and the inventory table inside the pane", () => {
        for (const c of CASES) {
            const label = `${c.width}px zoom ${c.zoom}`;
            const m = measured[`${c.width}@${c.zoom}`];
            expect(m.paneScroll, `${label}: pane scrollWidth`).toBeLessThanOrEqual(0);
            expect(m.panelOverflow, `${label}: panel outside pane`).toBeLessThanOrEqual(0);
            expect(m.reportOverflow, `${label}: report outside pane`).toBeLessThanOrEqual(0);
            expect(m.wrapOverflow, `${label}: table wrapper outside panel`).toBeLessThanOrEqual(0);
            expect(m.wrapClient, `${label}: table wrapper collapsed`).toBeGreaterThan(0);
            expect(m.pageScroll, `${label}: page scroll`).toBeLessThanOrEqual(0);
        }
    });
});