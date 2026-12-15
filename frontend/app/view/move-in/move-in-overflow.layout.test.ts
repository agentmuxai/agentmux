// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * #50237: the Move in pane in a 360px split, at zoom 100% and 125%. The report's long inventory path and the
 * Inventory table's minimum content width used to make the whole pane scroll sideways. jsdom has no layout, so
 * this measures the real compiled stylesheet in a headless browser: the table may scroll inside its own
 * wrapper, but every element must stay within the pane. It skips on a machine with no usable browser
 * (layout-browser.ts findBrowser).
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

// Inventory with the two overflow sources from Tilda's macOS look check: the table's min-content width, and
// the plan's long report path. The path is a no-space macOS home-directory path. Chromium can break at its
// slashes, so the engine-independent proof that the path wraps lives in move-in-summary.style.test.ts; this
// geometry test covers the pane at the reported size and zoom.
const PANEL = `<div class="move-in-panel" aria-labelledby="move-in-inventory-title">
<h2 id="move-in-inventory-title">Inventory</h2>
<p class="move-in-total">51 sessions · 4.2 MB · 6 projects</p>
<p class="move-in-muted">2 duplicates, each stored once</p>
<div class="move-in-table-wrap">
<table class="move-in-table"><thead><tr>
<th scope="col">Tool</th><th scope="col">Sessions</th><th scope="col">Range</th><th scope="col">Size</th>
</tr></thead><tbody>
<tr><th scope="row">Claude Code <span class="move-in-muted">8 sessions could not be read because the transcript folder moved to an external drive</span></th><td>1,234</td><td>2026-11-02 – 2026-12-15</td><td>123.4 MB</td></tr>
<tr><th scope="row">Codex</th><td>987</td><td>2026-11-02 – 2026-12-15</td><td>98.7 MB</td></tr>
<tr><th scope="row">Cursor</th><td>654</td><td>2026-11-02 – 2026-12-15</td><td>65.4 MB</td></tr>
</tbody></table></div>
<p class="move-in-muted move-in-report">Report: /Users/alexanderhamilton/Library/ApplicationSupport/AgentMux/movein/20261215T035500Zabcdef0123456789abcdef0123456789abcdef0123456789/inventory.json</p>
<div class="move-in-actions"><button class="ui-button">Run it again</button></div>
</div>`;

const ZOOMS = [1, 1.25];
const MEASURE = `
const result = {};
for (const zoom of ${JSON.stringify(ZOOMS)}) {
  const root = document.getElementById('host-' + zoom).querySelector('.move-in');
  const panel = root.querySelector('.move-in-panel');
  const wrap = root.querySelector('.move-in-table-wrap');
  const report = root.querySelector('.move-in-report');
  const right = (el) => el.getBoundingClientRect().right;
  result[zoom] = {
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
    const hosts = ZOOMS.map(
        (z) => `<div id="host-${z}" style="width:360px"><div class="move-in" style="--pane-zoom:${z}">${PANEL}</div></div>`,
    ).join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}\n${PANEL_WIDTH}</style>${hosts}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 900, height: 1200 },
    );
}, 90_000);

describe.skipIf(!BROWSER)("the Move in pane at 360px", () => {
    it("keeps the Inventory table and the report path inside the pane", () => {
        for (const zoom of ZOOMS) {
            const m = measured[String(zoom)];
            expect(m.paneScroll, `zoom ${zoom}: pane scrollWidth`).toBeLessThanOrEqual(0);
            expect(m.panelOverflow, `zoom ${zoom}: panel outside pane`).toBeLessThanOrEqual(0);
            expect(m.reportOverflow, `zoom ${zoom}: report outside pane`).toBeLessThanOrEqual(0);
            expect(m.wrapOverflow, `zoom ${zoom}: table wrapper outside panel`).toBeLessThanOrEqual(0);
            expect(m.wrapClient, `zoom ${zoom}: table wrapper collapsed`).toBeGreaterThan(0);
            expect(m.pageScroll, `zoom ${zoom}: page scroll`).toBeLessThanOrEqual(0);
        }
    });
});