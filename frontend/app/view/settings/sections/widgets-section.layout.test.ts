// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A widget's card in a narrow Settings pane, measured in a real browser: its name stays whole and what stands
 * beside it wraps under it, and nothing runs past the card's edge. Skips with no usable browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const ui = sass.compile(join(__dirname, "../../../element/ui/ui.scss")).css;
const settings = sass.compile(join(__dirname, "../settings.scss")).css;
const approval = sass.compile(join(__dirname, "widget-approval.scss")).css;
const TOKENS = `:root{--space-1:4px;--space-2:8px;--space-3:12px;--space-4:16px;--border-color:#ccc;--accent-color:#36c}
*{box-sizing:border-box}body{margin:0;font:13px/18px sans-serif}i{display:inline-block}`;
const LINE = 18;

interface Card {
    nameLines: number;
    /** How far the furthest text or box goes past the card's right edge. */
    past: number;
    /** Every part of the head stands on one line. */
    oneLine: boolean;
    /** The name starts on the icon's line. */
    besideIcon: boolean;
}
const MEASURE = `
const out = {};
for (const card of document.querySelectorAll("[data-case]")) {
    const edge = card.getBoundingClientRect().right;
    const rights = [...card.querySelectorAll("*")].flatMap((el) => {
        const text = document.createRange();
        text.selectNodeContents(el);
        return [el.getBoundingClientRect().right, ...[...text.getClientRects()].map((r) => r.right)];
    });
    const name = card.querySelector(".widget-row-name").getBoundingClientRect();
    const parts = [...(card.querySelector(".widget-row-head") ?? card).children].map((el) => el.getBoundingClientRect());
    out[card.dataset.case] = {
        nameLines: Math.round(name.height / ${LINE}),
        past: Math.max(0, ...rights.map((r) => r - edge)),
        oneLine: parts.every((p) => p.top < parts[0].bottom && p.bottom > parts[0].top),
        besideIcon: name.top < parts[0].bottom,
    };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

const ORIGIN = "https://measurements.weatherboardstaging.examplecompanyname.com";
const card = (name: string, width: number, title: string, extra = "") =>
    `<div data-case="${name}" class="widget-row" style="width:${width}px"><div class="widget-row-head"><i>x</i>` +
    `<span class="widget-row-name">${title}</span><span class="widget-row-version">1.0.0</span>` +
    `<span class="widget-row-kind">sandboxed</span>` +
    `<span class="widget-row-state state-needs_approval">Waiting for your approval</span></div>${extra}</div>`;
const prompt =
    `<div class="widget-row-permissions">Connect to ${ORIGIN}</div>` +
    `<div class="widget-approval"><div class="widget-approval-title">Install Weather board?</div>` +
    `<div class="widget-approval-details"><ul><li>Connect to ${ORIGIN}</li></ul></div></div>`;
const publisher = (name: string, width: number) =>
    `<div data-case="${name}" class="widget-publisher-row" style="width:${width}px"><span class="widget-row-name">examplepublisher</span>` +
    `<code>ab12-cd34-ef56-7890</code><span class="widget-row-confirm">Forget the key of examplepublisher?</span>` +
    `<button class="ui-button">Forget</button><button class="ui-button">Keep</button></div>`;

const measure = (cards: string, css = "") =>
    measureInBrowser<Record<string, Card>>(
        BROWSER!,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${ui}\n${settings}\n${approval}\n${css}</style>${cards}` +
            `<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 900, height: 900 }
    );

describe.skipIf(!BROWSER)("a widget's card in a narrow Settings pane", () => {
    it("keeps the name whole and wraps the rest under it", async () => {
        const r = await measure(card("narrow", 300, "Weather board") + card("narrowest", 180, "Weather board") + card("wide", 700, "Weather board"));
        expect(r.narrow).toEqual({ nameLines: 1, past: 0, oneLine: false, besideIcon: true });
        expect(r.narrowest).toEqual({ nameLines: 1, past: 0, oneLine: false, besideIcon: true });
        expect(r.wide).toEqual({ nameLines: 1, past: 0, oneLine: true, besideIcon: true });
    }, 30_000);

    it("wraps a name longer than the card beside its icon", async () => {
        const r = await measure(card("long", 220, "A weather board with a really rather long name"));
        expect(r.long).toMatchObject({ past: 0, besideIcon: true });
        expect(r.long.nameLines).toBeLessThanOrEqual(3);
    }, 30_000);

    it("keeps an address in the approval inside the card", async () => {
        const r = await measure(card("prompt", 300, "Weather board", prompt));
        expect(r.prompt.past).toBe(0);
    }, 30_000);

    it("keeps a publisher's name whole while it asks to forget the key", async () => {
        const r = await measure(publisher("publisher", 300));
        expect(r.publisher).toMatchObject({ nameLines: 1, past: 0 });
    }, 30_000);
});
