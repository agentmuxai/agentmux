// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Where "Load earlier messages" lands, with the pane's own stylesheets in a real browser. It is never drawn over a row,
 * above all when the content is one to two panes tall and the pane is at the bottom, and a reader scrolled up keeps
 * their row when the box goes and comes. It skips, rather than fails, with no usable browser (layout-browser.ts).
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = ["_document.scss", "_document-nodes.scss"].map((f) => sass.compile(join(__dirname, "../styles", f)).css).join("\n");

const PANE = 300;

const PAGE = `<!doctype html><html><head><style>:root{--space-0-5:2px;--space-1:4px}body{margin:0;font:13px sans-serif}${css}
.agent-view{position:relative;width:420px;height:${PANE}px}.row{flex-shrink:0;height:40px}button{height:22px}</style></head><body>
<script>
const BOX = '<div class="agent-load-earlier"><button>Load earlier messages</button></div>';
function pane(rows, follow) {
  document.body.innerHTML = '<div class="agent-view"><div class="agent-document" data-follow-state="' + follow + '">' + BOX
    + Array.from({ length: rows }, (_, i) => '<div class="row" id="row' + i + '">row ' + i + '</div>').join("") + '</div></div>';
  return document.querySelector(".agent-document");
}
function look(el) {
  const view = el.getBoundingClientRect();
  const button = el.querySelector("button").getBoundingClientRect();
  const seen = button.bottom > view.top && button.top < view.bottom;
  const over = [...el.querySelectorAll(".row")].filter((r) => {
    const b = r.getBoundingClientRect();
    return seen && b.top < button.bottom && b.bottom > button.top;
  }).length;
  return { seen, over, panes: el.scrollHeight / el.clientHeight };
}
const frames = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
(async () => {
  const out = {};
  let el = pane(3, "following");
  out.fits = look(el);
  el = pane(10, "following");
  el.scrollTop = el.scrollHeight;
  await frames();
  out.atBottom = look(el);
  el.scrollTop = 0;
  await frames();
  out.atTop = look(el);
  el = pane(10, "detached");
  el.scrollTop = 130;
  await frames();
  const row = document.getElementById("row4");
  const where = () => Math.round(row.getBoundingClientRect().top);
  const before = where();
  const box = el.querySelector(".agent-load-earlier");
  box.remove();
  await frames();
  const gone = where();
  el.prepend(box);
  await frames();
  out.reader = { before, gone, back: where() };
  const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
})();
</script></body></html>`;

interface Look {
    seen: boolean;
    over: number;
    panes: number;
}
interface Measured {
    fits: Look;
    atBottom: Look;
    atTop: Look;
    reader: { before: number; gone: number; back: number };
}

describe.skipIf(!BROWSER)("the Load earlier messages box, laid out", () => {
    it(
        "never lies over a row, and leaves a scrolled-up reader's row where it was",
        async () => {
            const m = await measureInBrowser<Measured>(BROWSER!, PAGE, { width: 600, height: 500, timeoutMs: 20_000 });
            expect(m.fits).toMatchObject({ seen: true, over: 0 });
            expect(m.atBottom.panes).toBeGreaterThan(1);
            expect(m.atBottom.panes).toBeLessThan(2);
            expect(m.atBottom, "at the bottom of one to two panes").toMatchObject({ seen: false, over: 0 });
            expect(m.atTop, "scrolled up to it").toMatchObject({ seen: true, over: 0 });
            expect(m.reader.gone).toBe(m.reader.before);
            expect(m.reader.back).toBe(m.reader.before);
        },
        30_000
    );
});
