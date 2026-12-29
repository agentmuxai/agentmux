// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Native controls (a date field's icon, an open select's list) are drawn for the app's theme, whatever the system is set
 * to. Asked of a real browser with pdf.js's style sheet after the theme's, as the built app has them. Skips with no browser.
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const frontend = join(__dirname, "..");

const MEASURE = `
const input = document.querySelector("input");
const scheme = () => [document.documentElement, input].map((e) => getComputedStyle(e).colorScheme); // perf:allow-layout-read — read twice in the test's own browser
const out = { dark: scheme(), button: getComputedStyle(document.documentElement).getPropertyValue("--button-secondary-bg-color").trim() };
document.documentElement.setAttribute("data-theme-polarity", "light");
out.light = scheme();
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

describe.skipIf(!BROWSER)("the colour scheme native controls are drawn in", () => {
    it("is the app theme's, not the one a library's style sheet asks for", async () => {
        const theme = sass.compile(join(frontend, "app/theme.scss"), { loadPaths: [frontend] }).css;
        const pdf = readFileSync(join(frontend, "../node_modules/pdfjs-dist/web/pdf_viewer.css"), "utf8");
        const html = `<!doctype html><meta charset="utf-8"><style>${theme}</style><style>${pdf}</style><input type="date"><script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<{ dark: string[]; light: string[]; button: string }>(BROWSER!, html, { width: 400, height: 200 });
        expect({ dark: r.dark, light: r.light }).toEqual({ dark: ["dark", "dark"], light: ["light", "light"] });
        // The one variable both style sheets name keeps the app's value.
        expect(r.button).toBe("rgba(127, 127, 127, 0.1)");
    });
});
