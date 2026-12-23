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
