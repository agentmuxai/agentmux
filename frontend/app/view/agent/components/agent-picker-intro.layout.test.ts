// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The New Agent intro stays inside a 360px pane at 100% and at 200%, with no sideways scroll.
 * Skips, rather than fails, on a machine with no usable browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "./layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const pickerCss = sass.compile(join(__dirname, "../styles/_picker.scss")).css;

const TOKENS = `:root{
  --main-text-color:#ddd;--text-xs:11px;--text-sm:12px;--font-sans:Arial,sans-serif;
  --space-1:4px;--space-2:8px;--space-3:12px;--space-4:16px;--leading-tight:1.2;
}
body{margin:0;background:#000;color:#ddd;font:13px Arial,sans-serif}
ul{list-style:none}
.pane{box-sizing:border-box;overflow:hidden}`;

const INTRO = `<div class="agent-picker-templates-intro">
<div data-testid="agent-templates-hint">
<p>Your agents work in a <strong>software factory</strong>.</p>
<ul data-first-list>
<li>Each card is a <strong>harness</strong>: the machine that does the work (Claude Code, Codex and others).</li>
<li>Next, you pick the <strong>model</strong>: the brain that drives it.</li>
</ul>
</div>
<div data-testid="agent-templates-managed-note">
<p data-after-list><strong>AgentMux sets up and keeps its own copy of each harness</strong>, apart from any you installed yourself. To use yours instead, switch on <strong>"Use my own installed harness"</strong> for it in <strong>Toolchain</strong>.</p>
<p>Each agent's <strong>login and settings</strong> are kept in its own folders.</p>
<p><strong>AgentMux keeps its files in its own folders.</strong> What it does outside them is what you choose or what the installer sets up:</p>
<ul>
<li>its folder on your <strong>PATH</strong></li>
<li>a <strong>start-at-login</strong> entry, if you switch it on</li>
<li>optional <strong>pairing</strong> with your other computers (your system may ask about it)</li>
<li>on Windows, a small <strong>service that guards the Vault key</strong></li>
</ul>
<p><strong>What an agent can touch depends on its kind:</strong></p>
<ul>
<li>A <strong>native agent</strong> works with your account's permissions, like any program you run.</li>
<li>A <strong>container agent</strong> runs in its own container and can't touch files outside the folders shared with it.</li>
</ul>
</div>
</div>`;

function pane(id: string, zoom: number): string {
    const body = `<div id="${id}" class="pane" style="width:360px"><div class="agent-view" style="zoom:${zoom}"><div class="agent-picker">${INTRO}</div></div></div>`;
    return body;
}

const MEASURE = `
const measure = (id) => {
  const pane = document.getElementById(id);
  const intro = pane.querySelector(".agent-picker-templates-intro");
  const list = intro.querySelector("[data-first-list]").getBoundingClientRect();
  const after = intro.querySelector("[data-after-list]").getBoundingClientRect();
  const zoom = list.width / intro.querySelector("[data-first-list]").offsetWidth || 1;
  return {
    overflow: intro.scrollWidth - intro.clientWidth,
    paneOverflow: pane.scrollWidth - pane.clientWidth,
    blockGap: (after.top - list.bottom) / zoom,
  };
};
const out = document.createElement("pre");
out.id = "result";
out.textContent = JSON.stringify({ full: measure("full"), zoomed: measure("zoomed") });
document.body.appendChild(out);
`;

let measured: { full: { overflow: number; paneOverflow: number; blockGap: number }; zoomed: { overflow: number; paneOverflow: number; blockGap: number } };

beforeAll(async () => {
    if (!BROWSER) return;
    measured = await measureInBrowser(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${pickerCss}</style>${pane("full", 1)}${pane("zoomed", 2)}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 800, height: 1200 }
    );
}, 90_000);

describe("the New Agent intro in a 360px pane", () => {
    it("does not scroll sideways at 100% or at 200%", () => {
        if (!BROWSER) return;
        expect(measured.full.overflow).toBeLessThanOrEqual(1);
        expect(measured.full.paneOverflow).toBeLessThanOrEqual(1);
        expect(measured.zoomed.overflow).toBeLessThanOrEqual(1);
        expect(measured.zoomed.paneOverflow).toBeLessThanOrEqual(1);
        // The first list and the next paragraph are not siblings. They still keep the block gap.
        expect(measured.full.blockGap).toBeGreaterThanOrEqual(7);
        expect(measured.zoomed.blockGap).toBeGreaterThanOrEqual(7);
    });
});
