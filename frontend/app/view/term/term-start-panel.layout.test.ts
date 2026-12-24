// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The start notice, measured in a real browser: in a narrow pane its message gets a row of its own instead of a
 * column a few words wide, and in a wide pane it stays on one line with the label and Retry. Skips with no browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
const sheet = (...path: string[]) =>
    sass.compile(join(__dirname, ...path), { loadPaths: [join(__dirname, "../../..")] }).css;
const css = [
    sheet("../../element/ui/pane-parts.scss"),
    sheet("../../element/ui/prompt-frame.scss"),
    sheet("term.scss"),
].join("\n");
const TOKENS = `:root{--space-1:4px;--space-1-5:6px;--space-2:8px;--text-xs:11px;--z-xterm-overlay:5}
body{margin:0;font:11px monospace}.view-term{position:relative;height:400px}`;
const MEASURE = `
const out = {};
for (const pane of document.querySelectorAll("[data-case]")) {
  const box = (s) => { const r = pane.querySelector(s).getBoundingClientRect(); return { top: r.top, bottom: r.bottom, left: r.left, right: r.right, width: r.width }; }; // perf:allow-layout-read — measured once in the test's own browser
  out[pane.dataset.case] = { panel: box(".term-start-panel"), head: box(".prompt-frame__head"), body: box(".ui-notice-body"), actions: box(".ui-notice-actions") };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;
const MESSAGE = `The terminal couldn't start: failed to spawn command: /var/folders/xx/${"a".repeat(40)}/not-executable`;
const pane = (name: string, width: number) =>
    `<div data-case="${name}" class="view-term" style="width:${width}px"><div class="ui-notice ui-notice--danger term-start-panel" data-prompt-class="blocked">` +
    `<div class="prompt-frame__head prompt-frame__head--inline"><i></i><span class="prompt-frame__label">Not started</span></div>` +
    `<div class="ui-notice-body">${MESSAGE}</div><div class="ui-notice-actions"><button type="button">Retry</button></div></div></div>`;

type Box = { top: number; bottom: number; left: number; right: number; width: number };
type Measured = Record<"panel" | "head" | "body" | "actions", Box>;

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
});
