// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The address bar's suggestions while a site's sign-in box is up, in a real browser: the box covers the page and not
 * the bar, so the list the bar drops over the page is what is seen and pressed there, not the box's dimmed layer.
 * Skips with no usable browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const compile = (rel: string) => sass.compile(join(__dirname, rel)).css;
const theme = compile("../../theme.scss");
/** A layer as the app sets it. */
const layer = (name: string) => `--${name}:${new RegExp(`--${name}:\\s*(\\d+)`).exec(theme)![1]};`;

const TOKENS = `:root{${["z-pane-overlay", "z-address-suggestions", "z-modal"].map(layer).join("")}--space-1:4px;--space-2:8px;
--space-6:24px;--text-sm:12px;--text-md:14px;--zoomfactor:1;--border-color:#444;--main-bg-color:#111;--main-text-color:#eee;
--modal-bg-color:#222;--form-element-bg-color:#1b1b1b;--font-mono:monospace;--duration-quick:0s;--ease-out:linear;--ease-emphasized:linear}
*{box-sizing:border-box}body{margin:0;background:#111;color:#eee}`;

/** The pane as BrowserViewInner lays it out: the bar with its open list, then the page's part with the box over it. */
const PANE = `<div style="width:700px;height:500px;position:relative"><div class="browser-view">
<div class="browser-nav-bar"><div class="browser-nav-bar-grid"><div class="browser-address-wrap"><input style="width:100%;height:28px">
<div class="browser-address-suggestions" role="listbox"><div class="browser-address-suggestion" style="height:120px">example.test</div></div>
</div></div></div>
<div class="modal-layer-mount modal-layer-mount--fill modal-layer-mount--part"><div class="browser-placeholder" style="flex:1"></div>
<div class="modal-root" data-scope="pane"><div class="modal-backdrop"></div><div class="modal-panel" data-size="fit">Sign in</div></div></div>
</div></div>`;

const MEASURE = `
const at = (x, y) => { const el = document.elementFromPoint(x, y); return el ? el.closest(".browser-address-suggestions,.modal-root,.browser-nav-bar")?.className ?? el.className : ""; };
const list = document.querySelector(".browser-address-suggestions").getBoundingClientRect();
const area = document.querySelector(".modal-layer-mount").getBoundingClientRect();
const out = { listBottomBelowBar: list.bottom > area.top + 60, onList: at(list.left + 20, list.bottom - 20), belowList: at(list.left + 20, list.bottom + 40) };
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);`;

describe.skipIf(!BROWSER)("address suggestions with a sign-in box up", () => {
    it("draw over the box's layer, which still covers the rest of the page", async () => {
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${compile("../../element/modal.scss")}\n${compile("./browser-view.scss")}</style>${PANE}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<{ listBottomBelowBar: boolean; onList: string; belowList: string }>(BROWSER!, html, { width: 800, height: 600 });
        expect(r.listBottomBelowBar, "the list reaches over the page's part").toBe(true);
        expect(r.onList).toContain("browser-address-suggestions");
        expect(r.belowList).toContain("modal-root");
    }, 60_000);
});
