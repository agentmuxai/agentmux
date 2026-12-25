// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The icon before a link, in a real browser: it keeps with the first word at every width, takes no line height, is not
 * part of the copied text, and is absent from a name that does not resolve. jsdom has no layout, so this compiles the
 * real stylesheet and measures; it skips, rather than fails, on a machine with no usable browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const CSS = sass.compile(join(__dirname, "link-icon.scss")).css;
const WORDS = "some words before <a class='link-icon link-icon--github' href='x'>a link of several words</a> after";
const WIDTHS = Array.from({ length: 60 }, (_, i) => 90 + i * 4);

const boxes = WIDTHS.map((w) => `<div class="box" style="width:${w}px">${WORDS}</div>`).join("");
const cases = ["entity-link--dead", "entity-link--plain"].map((c) => `<a class="link-icon link-icon--file ${c}" data-case="${c}" href="x">name</a>`).join(" ");

const HTML = `<!doctype html><meta charset="utf-8"><style>body{font:14px/20px monospace;margin:0}${CSS}</style>
<body>${boxes}
<div id="cases">${cases} <a class="link-icon link-icon--web" data-case="picture" href="x"><img width="16" height="16" alt=""></a></div>
<div id="bare">some words before <a href="x">a link of several words</a> after</div>
<div id="with">${WORDS}</div>
<script>
const firstWord = (a) => { const r = document.createRange(); r.setStart(a.firstChild, 0); r.setEnd(a.firstChild, 1); return r.getBoundingClientRect(); };
const split = [];
for (const box of document.querySelectorAll(".box")) {
  const a = box.querySelector("a");
  const fragment = a.getClientRects()[0];
  const letter = firstWord(a);
  // The icon's space opens the link's first fragment; the first letter must be on that same line, right after it.
  if (Math.abs(letter.top - fragment.top) > 1 || letter.left - fragment.left < 10) split.push(box.style.width);
}
const hidden = {};
for (const a of document.querySelectorAll("#cases a")) hidden[a.dataset.case] = [getComputedStyle(a, "::before").content, getComputedStyle(a).paddingLeft];
const range = document.createRange(); range.selectNodeContents(document.getElementById("with"));
const selection = getSelection(); selection.removeAllRanges(); selection.addRange(range);
const shown = document.querySelector("#with a");
const result = {
  split,
  hidden,
  copied: selection.toString(),
  content: getComputedStyle(shown, "::before").content,
  position: getComputedStyle(shown, "::before").position,
  heights: [document.getElementById("bare").getBoundingClientRect().height, document.getElementById("with").getBoundingClientRect().height],
};
const out = document.createElement("pre"); out.id = "result"; out.textContent = JSON.stringify(result); document.body.appendChild(out);
</script>`;

interface Measured {
    split: string[];
    hidden: Record<string, [string, string]>;
    copied: string;
    content: string;
    position: string;
    heights: [number, number];
}

describe.skipIf(!BROWSER)("the icon before a link", () => {
    let measured: Measured;
    beforeAll(async () => {
        measured = await measureInBrowser<Measured>(BROWSER!, HTML, { width: 800, height: 600 });
    }, 90_000);

    it("is on the line its first word is on, at every width", () => {
        expect(measured.split).toEqual([]);
    });

    it("is drawn out of the flow, so it changes no line's height", () => {
        expect(measured.position).toBe("absolute");
        expect(measured.content).not.toBe("none");
        expect(measured.heights[1]).toBe(measured.heights[0]);
    });

    it("is not part of the copied text", () => {
        expect(measured.copied.trim()).toBe("some words before a link of several words after");
    });

    it("is absent from a name that does not resolve and from a link that is a picture", () => {
        expect(measured.hidden).toEqual({
            "entity-link--dead": ["none", "0px"],
            "entity-link--plain": ["none", "0px"],
            picture: ["none", "0px"],
        });
    });
});
