// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Move in summary in a narrow split pane at zoom 125% (#50225): Masty's look check of PR #10102/#10108
 * found the summary overflowing to the right with the three next actions clipped. jsdom has no layout, so
 * this measures the real compiled stylesheet in a headless browser: the panel must contain every button,
 * and the page must not scroll sideways.
 *
 * The fixture mirrors MoveInSummary's markup (move-in-environment.tsx) with the same classes; the
 * assertions are on layout, not on a source string, so they fail if the CSS floor comes back.
 * It skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "move-in.scss")).css;

// The theme variables move-in.scss uses, at the pane's zoom. `zoom` scales layout the way
// block.tsx's --pane-zoom does; the measure is read back in zoomed CSS pixels.
const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--accent-fg-color:#082400;
--border-color:#333;--main-bg-color:#222;--panel-bg-color:#282828;--accent-line:#58c142;--accent-bg:#1d3317;--accent-bg-subtle:#182712;
--error-color:#e05656;--warning-color:#e0b956;--space-1:4px;--space-2:8px;--space-3:12px;--space-4:16px;
--text-xs:11px;--text-sm:12px;--text-base:13px;--text-lg:15px;--radius-sm:3px;--leading-tight:1.2;
--ui-height:24px;--ui-pad-y:4px;--ui-pad-x:8px;--ui-font-size:12px;--ui-font-weight:400;--ui-gap:6px;--ui-icon-size:12px;
--ui-tint-rest:12%;--ui-tint-hover:20%;--ui-line-accent:#3f7a34;--ui-fg:#ddd;--ui-fg-hover:#fff;--ui-line:#333;--ui-bg:transparent;
--duration-decorative-instant:0s;--ease-standard:linear;--cursor-interactive:pointer;--cursor-default:default}
body{margin:0;background:#111;color:#ddd;font:12px Arial,sans-serif}
.ui-button{box-sizing:border-box;min-height:var(--ui-height);padding:var(--ui-pad-y) var(--ui-pad-x);font:inherit;font-size:var(--ui-font-size);
font-weight:var(--ui-font-weight);line-height:var(--leading-tight);white-space:nowrap;color:var(--ui-fg);background:var(--ui-bg);
border:1px solid var(--ui-line);border-radius:var(--radius-sm);cursor:pointer;display:inline-flex;align-items:center;gap:var(--ui-gap)}`;

// The three next actions, an agent's Start button and a Vault request row: the places that clipped.
const SUMMARY = `<div class="move-in">
  <div class="move-in-summary">
    <h2>Move in</h2>
    <div class="move-in-summary__next">
      <h3>What happens next</h3>
      <div class="move-in-actions">
        <button class="ui-button">Start Webby</button>
        <button class="ui-button">Open the Move in board (2 cards)</button>
        <button class="ui-button">Keep importing</button>
      </div>
    </div>
    <div class="move-in-summary__grid">
      <div class="move-in-summary__section">
        <h3>What I found</h3>
        <ul class="move-in-summary__list">
          <li class="move-in-summary__row">
            <div class="move-in-summary__row-main">
              <span class="move-in-summary__strong">Webby</span>
              <span class="move-in-muted">Site</span>
              <span class="move-in-muted">2 sessions</span>
            </div>
            <div class="move-in-actions"><button class="ui-button">Start Webby</button></div>
          </li>
        </ul>
      </div>
      <div class="move-in-summary__section">
        <h3>Needs from you</h3>
        <ul class="move-in-summary__list">
          <li class="move-in-summary__row">
            <div class="move-in-summary__row-main">
              <span class="move-in-summary__strong">STRIPE_API_KEY</span>
              <span class="move-in-muted">claude_code session s1 line 4</span>
            </div>
            <div class="move-in-actions">
              <button class="ui-button">Fill in Vault</button>
              <button class="ui-button">Defer</button>
              <button class="ui-button">Dismiss</button>
            </div>
          </li>
        </ul>
      </div>
    </div>
  </div>
</div>`;

// A 278px pane at zoom 125% (Masty's look-check size), and a wider one where
// two columns still fit. The measure is in the pane's own zoomed pixels.
const WIDTHS = [278, 335, 420];

const MEASURE = `
const result = {};
for (const w of ${JSON.stringify(WIDTHS)}) {
  const host = document.getElementById('host-' + w);
  host.style.width = w + 'px';
  const summary = host.querySelector('.move-in-summary');
  const box = summary.getBoundingClientRect();
  const buttons = [...summary.querySelectorAll('.move-in-actions button')];
  result[w] = {
    summaryRight: Math.round(box.right * 10) / 10,
    hostRight: Math.round(host.getBoundingClientRect().right * 10) / 10,
    pageScroll: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    // Every button stays inside the summary and inside the pane: no clipped action.
    outside: buttons.filter((b) => {
      const r = b.getBoundingClientRect();
      return r.left < box.left - 0.5 || r.right > box.right + 0.5 || r.right > host.getBoundingClientRect().right + 0.5;
    }).length,
    // Buttons may wrap their label, but never be squeezed to nothing.
    collapsed: buttons.filter((b) => b.getBoundingClientRect().width < 12).length,
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    summaryRight: number;
    hostRight: number;
    pageScroll: number;
    outside: number;
    collapsed: number;
}

let measured: Record<string, Measured> = {};

beforeAll(async () => {
    if (!BROWSER) return;
    const hosts = WIDTHS.map((w) => `<div id="host-${w}" style="zoom:1.25">${SUMMARY}</div>`).join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${hosts}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 800, height: 900 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("the Move in summary in a narrow pane at zoom 125%", () => {
    it("keeps every action inside the summary and the pane", () => {
        for (const w of WIDTHS) {
            const m = measured[String(w)];
            expect(m.outside, `${w}px: actions outside the summary`).toBe(0);
            expect(m.summaryRight, `${w}px: summary right`).toBeLessThanOrEqual(m.hostRight + 0.5);
            expect(m.collapsed, `${w}px: collapsed action`).toBe(0);
        }
    });

    it("does not scroll the page sideways", () => {
        for (const w of WIDTHS) {
            expect(measured[String(w)].pageScroll, `${w}px: page scroll`).toBeLessThanOrEqual(0);
        }
    });
});