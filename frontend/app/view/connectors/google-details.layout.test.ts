// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An account's line in the Google tile, in a real browser: a long address wraps, and its status dot never takes a line
 * of its own, at any width. jsdom has no layout, so this compiles the real stylesheet and measures; it skips, rather
 * than fails, on a machine with no usable browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const CSS = sass.compile(join(__dirname, "google-details.scss")).css;
const DOT = ".ui-status-dot{display:inline-block;flex:none;width:8px;height:8px;border:1px solid transparent}";
const ADDRESSES = ["christopher.montgomery@customerprojects.example.com", "samantha.longfellow-winterbourne@customer-projects.example.com", "me@example.com"];
const WIDTHS = Array.from({ length: 240 }, (_, i) => 120 + i * 2);

// The line as the component builds it (the jsdom test holds it to this shape).
const line = (address: string, width: number) => `<div class="google-account-line" style="width:${width}px"><span class="google-account-who">
<span style="flex:none;width:16px;height:16px"></span><span class="google-account-name">${address.slice(0, -3)}<span class="google-account-end">${address.slice(-3)}<span class="ui-status-dot"></span></span></span></span></div>`;

const HTML = `<!doctype html><meta charset="utf-8"><style>body{font:14px/20px monospace;margin:0}${DOT}${CSS}</style>
<body>${ADDRESSES.flatMap((a) => WIDTHS.map((w) => line(a, w))).join("")}
<script>
const alone = [];
let wrapped = 0;
for (const row of document.querySelectorAll(".google-account-line")) {
  const end = row.querySelector(".google-account-end");
  const range = document.createRange(); range.setStart(end.firstChild, end.firstChild.length - 1); range.setEnd(end.firstChild, end.firstChild.length);
  const letter = range.getBoundingClientRect();
  const dot = end.querySelector(".ui-status-dot").getBoundingClientRect();
  if (row.querySelector(".google-account-name").getBoundingClientRect().height > 25) wrapped++;
  // On the last letter's line, after it.
  if (dot.top >= letter.bottom || dot.bottom <= letter.top || dot.left < letter.right) alone.push(row.style.width);
}
const out = document.createElement("pre"); out.id = "result"; out.textContent = JSON.stringify({ alone, wrapped }); document.body.appendChild(out);
</script>`;

describe.skipIf(!BROWSER)("an account's line in the Google tile", () => {
    let measured: { alone: string[]; wrapped: number };
    beforeAll(async () => {
        measured = await measureInBrowser<{ alone: string[]; wrapped: number }>(BROWSER!, HTML, { width: 800, height: 600 });
    }, 90_000);

    it("keeps the status dot on the line of the address's last letter, however the address wraps", () => {
        expect(measured.wrapped).toBeGreaterThan(100);
        expect(measured.alone).toEqual([]);
    });
});
