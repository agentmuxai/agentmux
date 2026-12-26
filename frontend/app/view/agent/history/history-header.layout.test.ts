// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The History header's buttons, measured in a real browser: in a narrow pane at 200% zoom their words wrap inside the
 * button instead of running past the pane's edge. Skips with no browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
const sheet = (...path: string[]) =>
    sass.compile(join(__dirname, ...path), { loadPaths: [join(__dirname, "../../../..")] }).css;
const TOKENS = `:root{--ui-height:22px;--ui-pad-x:8px;--ui-pad-y:3px;--ui-font-size:11px;--ui-icon-size:11px;--ui-gap:4px;--space-1:4px;--space-2:8px;--text-xs:11px;--text-sm:12px;--leading-tight:1.2}
body{margin:0;font:11px monospace}`;
const MEASURE = `
const out = {};
for (const pane of document.querySelectorAll("[data-case]")) {
  const box = (e) => { const r = e.getBoundingClientRect(); return { left: r.left, right: r.right, height: r.height, scrollWidth: e.scrollWidth, clientWidth: e.clientWidth }; }; // perf:allow-layout-read — measured once in the test's own browser
  out[pane.dataset.case] = { pane: box(pane), buttons: [...pane.querySelectorAll("button")].map(box) };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;
const button = (cls: string, words: string) =>
    `<button type="button" class="ui-button ui-tone-quiet ui-density-compact ${cls}"><i style="width:11px;flex:none"></i>${words}</button>`;
const pane = (width: number, zoom: number) =>
    `<div data-case="w${width}z${zoom}" style="width:${width}px"><div class="agent-history-header" style="zoom:${zoom}">` +
    `<div class="agent-history-title">History</div>${button("agent-history-back", "Back to conversation")}` +
    `${button("agent-history-jump-latest", "New messages, go to the latest")}</div></div>`;

type Box = { left: number; right: number; height: number; scrollWidth: number; clientWidth: number };

describe.skipIf(!BROWSER)("the History header's layout", () => {
    it("keeps each button and its words inside a narrow pane at 200%, on one line in a wide one", async () => {
        const css = [sheet("../../../element/ui/ui.scss"), sheet("../agent-view.scss")].join("\n");
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${pane(240, 2)}${pane(300, 2)}${pane(900, 1)}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<Record<string, { pane: Box; buttons: Box[] }>>(BROWSER!, html, { width: 1000, height: 900 });

        for (const name of ["w240z2", "w300z2"]) {
            const { pane, buttons } = r[name];
            expect(buttons).toHaveLength(2);
            for (const b of buttons) {
                expect(b.left, `${name} ${JSON.stringify(b)}`).toBeGreaterThanOrEqual(pane.left);
                expect(b.right, `${name} ${JSON.stringify(b)}`).toBeLessThanOrEqual(pane.right + 0.5);
                expect(b.scrollWidth, `${name}: the words stay inside the button`).toBeLessThanOrEqual(b.clientWidth + 1);
            }
        }
        const [back, latest] = r.w900z1.buttons;
        expect(back.height, "one line each where there is room").toBe(latest.height);
        expect(back.height).toBeLessThan(30);
    });
});
