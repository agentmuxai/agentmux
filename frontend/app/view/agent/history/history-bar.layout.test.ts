// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What Agent History has below its transcript, measured in a real browser: the Up arrow is exactly where the bar is told
 * the conversation shows it, with Next and without, at any zoom; no button runs past a narrow pane's edge; and in a short
 * pane the choices scroll, so the arrows and some of the transcript stay. Skips with no browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const sheet = (...path: string[]) =>
    sass.compile(join(__dirname, ...path), { loadPaths: [join(__dirname, "../../../..")] }).css;
const TOKENS = `:root{--border-color:#888;--ui-height:22px;--ui-pad-x:8px;--ui-pad-y:3px;--ui-font-size:11px;--ui-icon-size:11px;--ui-gap:4px;--space-1:4px;--space-2:8px;--text-xs:11px;--text-sm:12px;--leading-tight:1.2}
body{margin:0;font:11px monospace}`;
const MEASURE = `
const out = {};
for (const pane of document.querySelectorAll("[data-case]")) {
  const box = (e) => { const r = e.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, scrollWidth: e.scrollWidth, clientWidth: e.clientWidth, scrollHeight: e.scrollHeight, clientHeight: e.clientHeight }; }; // perf:allow-layout-read — measured once in the test's own browser
  const one = (c) => { const e = pane.querySelector(c); return e && box(e); };
  out[pane.dataset.case] = { pane: box(pane), body: one(".agent-history-body"), controls: one(".agent-history-controls"), up: one(".agent-jump-last-message"), next: one(".agent-jump-next-message"), buttons: [...pane.querySelectorAll("button")].map(box) };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;
const button = (cls: string, words = "") =>
    `<button type="button" class="ui-button ui-tone-quiet ui-density-compact ${cls}"><i style="width:11px;flex:none"></i>${words}</button>`;

/** An arrow as wide as in the app. */
const arrow = (cls: string) => button(`${cls}" style="padding-inline:4px`);

interface Case {
    width: number;
    height: number;
    zoom: number;
    right: number;
    bottom: number;
    next: boolean;
}
const nameOf = (c: Case): string => `${c.width}x${c.height} zoom ${c.zoom} right ${c.right} bottom ${c.bottom}${c.next ? " next" : ""}`;
const pane = (c: Case): string => `
<div data-case="${nameOf(c)}" style="width:${c.width}px;height:${c.height}px;--zoomfactor:${c.zoom}"><div class="agent-history-view" style="height:100%;display:flex;flex-direction:column">
  <div class="agent-history-body"></div>
  <div class="agent-history-bar" style="--jump-right:${c.right}px;--jump-bottom:${c.bottom}px">
    <div class="agent-history-controls">${button("", "Show older")}${button("", "Show newer")}${button("", "Back to latest")}${button("agent-history-jump-latest", "New messages, go to the latest")}</div>
    <div class="agent-history-strip"><div class="agent-history-title">History</div>${c.next ? arrow("agent-jump-next-message") : ""}${arrow("agent-jump-last-message")}
      <div class="agent-history-back-room">${button("agent-history-back", `<span class="agent-history-back-word">Back</span>`)}</div></div>
    <div class="agent-history-meta">Dec 27, 1:42 AM – Dec 27, 1:55 AM · lines 1–5990 of 10934</div>
  </div></div></div>`;

type Box = Record<"left" | "right" | "top" | "bottom" | "scrollWidth" | "clientWidth" | "scrollHeight" | "clientHeight", number>;
type Measured = { pane: Box; body: Box; controls: Box; up: Box; next: Box | null; buttons: Box[] };

const CASES: Case[] = [
    { width: 280, height: 500, zoom: 1, right: 75, bottom: 34 },
    { width: 280, height: 700, zoom: 2, right: 75, bottom: 34 },
    { width: 595, height: 500, zoom: 1.6, right: 75, bottom: 110 },
    { width: 900, height: 500, zoom: 1, right: 121, bottom: 50 },
    { width: 280, height: 220, zoom: 1.6, right: 75, bottom: 34 },
].flatMap((c) => [false, true].map((next) => ({ ...c, next })));

describe.skipIf(!BROWSER)("the bottom of Agent History", () => {
    it("shows Up where the conversation has it, keeps every button in the pane, and leaves room for the transcript", async () => {
        const css = [sheet("../../../element/ui/ui.scss"), sheet("../agent-view.scss")].join("\n");
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${CASES.map(pane).join("")}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<Record<string, Measured>>(BROWSER!, html, { width: 1000, height: 6000 });

        for (const c of CASES) {
            const name = nameOf(c);
            const m = r[name];
            expect((m.pane.right - m.up.right) / c.zoom, `${name}: from the right`).toBeCloseTo(c.right, 0);
            expect((m.pane.bottom - m.up.bottom) / c.zoom, `${name}: from the bottom`).toBeCloseTo(c.bottom, 0);
            if (c.next) expect(m.next!.right, `${name}: Next is left of Up`).toBeLessThan(m.up.left);
            for (const b of m.buttons) {
                expect(b.left, `${name} ${JSON.stringify(b)}`).toBeGreaterThanOrEqual(m.pane.left);
                expect(b.right, `${name} ${JSON.stringify(b)}`).toBeLessThanOrEqual(m.pane.right + 0.5);
                expect(b.scrollWidth, `${name}: the words stay inside the button`).toBeLessThanOrEqual(b.clientWidth + 1);
            }
            expect(m.body.bottom - m.body.top, `${name}: room for the transcript`).toBeGreaterThan(c.height / 5);
        }
        const short = r[nameOf({ width: 280, height: 220, zoom: 1.6, right: 75, bottom: 34, next: true })];
        expect(short.controls.scrollHeight, "a short pane: the choices scroll").toBeGreaterThan(short.controls.clientHeight);
        const wide = r[nameOf({ width: 900, height: 500, zoom: 1, right: 121, bottom: 50, next: false })];
        expect(new Set(wide.buttons.slice(0, 4).map((b) => b.top)).size, "a wide one: one line").toBe(1);
    });
});
