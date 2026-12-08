// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * `entryCssHeight` against the height the document list used to read, in a real browser: the border-box height a
 * ResizeObserver reports equals `getBoundingClientRect().height / zoom`, under a zoomed ancestor too (the agent view runs at a
 * CSS zoom). It skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { describe, expect, it } from "vitest";

import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const ZOOMS = [1, 0.8, 1.25];
const HEIGHTS = [20, 57.5, 133.25, 480];

const PAGE = `<!doctype html><html><body style="margin:0">
${ZOOMS.map((z, zi) => `<div style="zoom:${z};width:400px">${HEIGHTS.map((h, hi) => `<div id="r${zi}_${hi}" data-zoom="${z}" style="height:${h}px;border:1px solid #000;padding:3px;box-sizing:border-box"></div>`).join("")}</div>`).join("")}
<script>
const TOTAL = ${ZOOMS.length * HEIGHTS.length};
const out = [];
const seen = new Set();
let done = false;
const ro = new ResizeObserver((entries) => {
  for (const e of entries) {
    if (seen.has(e.target)) continue;
    seen.add(e.target);
    const zoom = Number(e.target.dataset.zoom);
    out.push({ zoom, borderBox: e.borderBoxSize[0].blockSize, read: e.target.getBoundingClientRect().height / zoom, css: e.target.style.height });
  }
  // One observation per element, and the result only once every one has reported: a delivery can be split across
  // callbacks, and a result written after the first would be a partial list.
  if (done || out.length < TOTAL) return;
  done = true;
  const pre = document.createElement('pre'); pre.id = 'result'; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
});
document.querySelectorAll('[id^=r]').forEach((el) => ro.observe(el));
</script></body></html>`;

interface Row {
    zoom: number;
    borderBox: number;
    read: number;
    css: string;
}

describe.skipIf(!BROWSER)("a resize report's border-box height", () => {
    it(
        "is the height the list read from layout before, in unzoomed CSS pixels, at every zoom",
        async () => {
            // The page answers from a ResizeObserver, after its first frames; the harness waits for the result (and
            // reports the browser's stderr and the page's DOM if it never comes) rather than dumping the DOM at load.
            const rows = await measureInBrowser<Row[]>(BROWSER!, PAGE, { width: 800, height: 1200, timeoutMs: 20_000 });
            expect(rows).toHaveLength(ZOOMS.length * HEIGHTS.length);
            for (const r of rows) {
                expect(r.borderBox, `zoom ${r.zoom}, height ${r.css}`).toBeCloseTo(r.read, 1);
                expect(r.borderBox).toBeCloseTo(parseFloat(r.css), 1);
            }
        },
        30_000
    );
});
