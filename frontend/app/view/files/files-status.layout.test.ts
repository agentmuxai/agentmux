// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Files pane's status line, measured in a real browser. A message there can end in a warning (tags and other
 * attributes are not kept), so in a narrow pane it has to wrap instead of being cut off. Skips where there is no
 * usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "files.scss"), { loadPaths: [join(__dirname, "../..")] }).css;

const WARNING = "Copied alpha-notes.txt. Tags and other extended attributes are not kept over SSH.";

const line = (id: string, inner: string) => `<div style="width:300px"><div class="files-status" id="${id}">${inner}</div></div>`;

const HTML = `<!doctype html><meta charset="utf-8"><style>body{margin:0;font:13px/18px monospace}${css}</style>
${line("message", `<span class="files-status-message">${WARNING}</span>`)}
${line("error", `<span class="files-status-message files-status-error">${WARNING}</span>`)}
${line("name", `<span class="files-status-message">Copied ${"a-very-long-file-name".repeat(3)}.txt.</span>`)}
${line("summary", `<span>${"12 items, 3 selected, ".repeat(4)}</span>`)}
<script>
const result = {};
for (const el of document.querySelectorAll('.files-status')) {
  result[el.id] = { cut: el.scrollWidth - el.clientWidth, height: el.getBoundingClientRect().height };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);
</script>`;

let measured: Record<string, { cut: number; height: number }> = {};

if (BROWSER)
    beforeAll(async () => {
        measured = await measureInBrowser(BROWSER, HTML, { width: 400, height: 600 });
    }, 90_000);

describe.skipIf(!BROWSER)("the Files pane's status line in a 300px pane", () => {
    it.each(["message", "error", "name"])("shows the whole %s", (id) => {
        expect(measured[id].cut).toBe(0);
        expect(measured[id].height).toBeGreaterThan(36);
    });

    it("keeps the folder's summary to one line", () => {
        expect(measured.summary.cut).toBeGreaterThan(0);
        expect(measured.summary.height).toBeLessThan(36);
    });
});
