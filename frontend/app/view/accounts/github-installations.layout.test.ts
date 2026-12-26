// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The GitHub installation rows in a narrow pane, measured in a real browser: with an organization name of GitHub's longest
 * (39 characters) the text beside it stays readable and the button stays in the pane. It skips, rather than fails, on a
 * machine with no usable browser (layout-browser.ts findBrowser).
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "../identity/styles/_detail.scss")).css;
const NAME = "@" + "w".repeat(39);

const row = (value: string, action: string): string =>
    `<div class="identity-detail-field github-installation-row"><span class="identity-detail-label">${NAME}</span>` +
    `<span class="identity-detail-value">${value}</span><button style="white-space:nowrap;flex-shrink:0;padding:2px 8px">${action}</button></div>`;

const page = (width: number): string => `<!doctype html><style>:root{--space-1:4px;--space-1-5:6px;--text-xs:11px;--text-sm:12px;--secondary-text-color:#999}
body{margin:0;font:13px Arial,sans-serif;line-height:16px}${css}</style>
<div id="pane" style="width:${width}px">${row("All repositories", "Unlink")}${row("Unlinked by you", "Link")}</div>
<script>
const r = (el) => el.getBoundingClientRect();
const out = {
  paneRight: r(document.getElementById("pane")).right,
  values: [...document.querySelectorAll(".identity-detail-value")].map((el) => ({ width: r(el).width, height: r(el).height })),
  buttonRights: [...document.querySelectorAll("button")].map((el) => r(el).right),
};
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
</script>`;

type Measured = { paneRight: number; values: { width: number; height: number }[]; buttonRights: number[] };

it("the rows the styles are written for are the ones the section draws", () => {
    const source = readFileSync(join(__dirname, "GithubInstallationsSection.tsx"), "utf8");
    expect(source.match(/identity-detail-field github-installation-row/g)).toHaveLength(2);
});

describe.skipIf(!BROWSER)("a GitHub installation row with the longest organization name", () => {
    it.each([297, 420])("keeps its text readable and its button inside a %ipx pane", async (width) => {
        const m = await measureInBrowser<Measured>(BROWSER!, page(width), { width: 600, height: 500 });
        for (const value of m.values) expect(value.height, JSON.stringify(m)).toBeLessThanOrEqual(36);
        for (const right of m.buttonRights) expect(right, JSON.stringify(m)).toBeLessThanOrEqual(m.paneRight + 1);
    });
});

const DETAIL_TOKENS = `:root{--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--text-xs:11px;--text-sm:12px;
--secondary-text-color:#999;--border-color:#ccc;--accent-color:#06f;--accent-bg-subtle:#eef;--space-4:16px}
body{margin:0;font:13px Consolas,monospace;line-height:16px}${css}`;
const detailPane = (width: number, field: string) =>
    `<div id="pane" style="width:${width}px"><div class="identity-accounts-list"><div class="identity-account-panel">${field}</div></div></div>`;
const shortRow = `<div class="identity-detail-field github-installation-row"><span class="identity-detail-label">@made-up</span>` +
    `<span class="identity-detail-value">12 repositories</span><button style="white-space:nowrap;flex-shrink:0;padding:2px 8px">Unlink</button></div>`;

describe.skipIf(!BROWSER)("identity detail rows in a narrow pane", () => {
    it("keeps a short installation row's Unlink button at the right at 237px", async () => {
        const html = `<!doctype html><style>${DETAIL_TOKENS}</style>${detailPane(237, shortRow)}<script>
const r = (el) => el.getBoundingClientRect();
const row = document.querySelector(".github-installation-row");
const button = row.querySelector("button");
const pane = document.getElementById("pane");
const out = { paneRight: r(pane).right, rowLeft: r(row).left, rowRight: r(row).right, buttonLeft: r(button).left, buttonRight: r(button).right };
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
</script>`;
        const m = await measureInBrowser<{ paneRight: number; rowLeft: number; rowRight: number; buttonLeft: number; buttonRight: number }>(
            BROWSER!,
            html,
            { width: 600, height: 400 }
        );
        expect(m.buttonRight, JSON.stringify(m)).toBeGreaterThanOrEqual(m.rowRight - 1);
        expect(m.buttonRight, JSON.stringify(m)).toBeLessThanOrEqual(m.paneRight + 1);
        expect(m.buttonLeft, JSON.stringify(m)).toBeGreaterThan(m.rowLeft + 1);
    });

    it("keeps the Created date and time tokens whole at 260px", async () => {
        const value = "12/25/2026, 12:34:56 PM";
        const field = `<div class="identity-detail-field"><span class="identity-detail-label">Created</span>` +
            `<span class="identity-detail-value" id="created">${value}</span></div>`;
        // A classic scrollbar takes 15px from the pane on Windows and Linux (the harness browser hides scrollbars).
        const html = `<!doctype html><style>${DETAIL_TOKENS}\n.identity-accounts-list{padding-right:23px}</style>${detailPane(260, field)}<script>
const el = document.getElementById("created");
const text = el.firstChild;
const tops = (from, to) => {
  const out = [];
  for (let i = from; i < to; i++) {
    const range = document.createRange();
    range.setStart(text, i);
    range.setEnd(text, i + 1);
    const r = range.getBoundingClientRect();
    out.push(r.top);
  }
  return out;
};
const span = (from, to) => { const t = tops(from, to); return Math.max(...t) - Math.min(...t); };
const pane = document.getElementById("pane");
const field = el.closest(".identity-detail-field");
const pre = document.createElement("pre"); pre.id = "result";
pre.textContent = JSON.stringify({
  paneRight: pane.getBoundingClientRect().right,
  fieldRight: field.getBoundingClientRect().right,
  valueRight: el.getBoundingClientRect().right,
  dateSpread: span(0, 10),
  timeSpread: span(12, 20),
});
document.body.appendChild(pre);
</script>`;
        const m = await measureInBrowser<{ paneRight: number; fieldRight: number; valueRight: number; dateSpread: number; timeSpread: number }>(
            BROWSER!,
            html,
            { width: 600, height: 400 }
        );
        expect(m.dateSpread, JSON.stringify(m)).toBeLessThanOrEqual(0.5);
        expect(m.timeSpread, JSON.stringify(m)).toBeLessThanOrEqual(0.5);
        expect(m.valueRight, JSON.stringify(m)).toBeLessThanOrEqual(m.fieldRight + 0.5);
        expect(m.valueRight, JSON.stringify(m)).toBeLessThanOrEqual(m.paneRight + 1);
    });
});
