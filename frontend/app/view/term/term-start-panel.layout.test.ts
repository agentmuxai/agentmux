// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The start notice, measured in a real browser: in a narrow pane its message gets a row of its own instead of a
 * column a few words wide, and in a wide pane it stays on one line with the label and Retry. Skips with no browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const sheet = (...path: string[]) =>
    sass.compile(join(__dirname, ...path), { loadPaths: [join(__dirname, "../../..")] }).css;
const css = [
    sheet("../../element/ui/pane-parts.scss"),
    sheet("../../element/ui/prompt-frame.scss"),
    sheet("term.scss"),
].join("\n");
const TOKENS = `:root{--space-1:4px;--space-1-5:6px;--space-2:8px;--text-xs:11px;--z-xterm-overlay:5}
body{margin:0;font:11px monospace}.view-term{position:relative}`;
const MEASURE = `
const out = {};
for (const pane of document.querySelectorAll("[data-case]")) {
  const box = (s) => { const r = pane.querySelector(s).getBoundingClientRect(); return { top: r.top, bottom: r.bottom, left: r.left, right: r.right, width: r.width }; }; // perf:allow-layout-read — measured once in the test's own browser
  const panel = pane.querySelector(".term-start-panel");
  out[pane.dataset.case] = { top: panel.getBoundingClientRect().top - pane.getBoundingClientRect().top, scrolls: panel.scrollHeight > panel.clientHeight + 1, view: box(".term-start-panel").left - pane.getBoundingClientRect().left, fits: panel.scrollWidth <= panel.clientWidth + 1, panel: box(".term-start-panel"), head: box(".prompt-frame__head"), body: box(".ui-notice-body"), actions: box(".ui-notice-actions") }; // perf:allow-layout-read — measured once in the test's own browser
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;
const MESSAGE = `The terminal couldn't start: failed to spawn command: /var/folders/xx/${"a".repeat(40)}/not-executable`;
const pane = (name: string, width: number, zoom = 1, height = 400) =>
    `<div data-case="${name}" class="view-term" style="width:${width}px;height:${height}px;--pane-zoom:${zoom}"><div class="ui-notice ui-notice--danger term-start-panel" data-prompt-class="blocked">` +
    `<div class="prompt-frame__head prompt-frame__head--inline"><i></i><span class="prompt-frame__label">Not started</span></div>` +
    `<div class="ui-notice-body">${MESSAGE}</div><div class="ui-notice-actions"><button type="button">Retry</button></div></div></div>`;

type Box = { top: number; bottom: number; left: number; right: number; width: number };
type Measured = Record<"panel" | "head" | "body" | "actions", Box> & { view: number; fits: boolean; top: number; scrolls: boolean };

describe.skipIf(!BROWSER)("the start notice's layout", () => {
    it("gives the message its own row when narrow, and keeps one line of parts when wide", async () => {
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${pane("narrow", 300)}${pane("wide", 900)}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<Record<"narrow" | "wide", Measured>>(BROWSER!, html, { width: 1000, height: 900 });

        const { panel, head, body, actions } = r.narrow;
        expect(body.width).toBeGreaterThan(panel.width * 0.85);
        expect(body.top).toBeGreaterThanOrEqual(Math.max(head.bottom, actions.bottom) - 1);
        expect(actions.right).toBeLessThanOrEqual(panel.right);

        expect(r.wide.body.left).toBeGreaterThanOrEqual(r.wide.head.right);
        expect(r.wide.actions.left).toBeGreaterThanOrEqual(r.wide.body.right);
    });

    it("takes the pane's zoom, as the terminal's text does, and still fits a narrow pane", async () => {
        const cases = pane("narrow", 302) + pane("narrow200", 302, 2) + pane("wide", 1500) + pane("wide200", 1500, 2);
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${cases}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<Record<"narrow" | "narrow200" | "wide" | "wide200", Measured>>(BROWSER!, html, {
            width: 1600,
            height: 1800,
        });

        const headHeight = (m: Measured) => m.head.bottom - m.head.top;
        expect(headHeight(r.narrow200)).toBeGreaterThan(headHeight(r.narrow) * 1.8);
        expect(headHeight(r.wide200)).toBeGreaterThan(headHeight(r.wide) * 1.8);

        for (const m of [r.narrow, r.narrow200, r.wide, r.wide200]) {
            expect(m.fits).toBe(true);
            expect(m.view).toBeGreaterThanOrEqual(0);
            expect(m.body.right).toBeLessThanOrEqual(m.panel.right);
            expect(m.actions.right).toBeLessThanOrEqual(m.panel.right);
        }
        const { head, body, actions } = r.narrow200;
        expect(body.top).toBeGreaterThanOrEqual(Math.max(head.bottom, actions.bottom) - 1);
        expect(r.wide200.body.left).toBeGreaterThanOrEqual(r.wide200.head.right);
    });

    it("stays inside a short pane and scrolls, with the label and Retry in view", async () => {
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${pane("short", 302, 2, 317)}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const { short } = await measureInBrowser<Record<"short", Measured>>(BROWSER!, html, { width: 800, height: 900 });

        expect(short.top).toBeGreaterThanOrEqual(0);
        expect(short.scrolls).toBe(true);
        for (const part of [short.head, short.actions]) {
            expect(part.top).toBeGreaterThanOrEqual(short.panel.top);
            expect(part.bottom).toBeLessThanOrEqual(short.panel.bottom);
        }
    });
});
