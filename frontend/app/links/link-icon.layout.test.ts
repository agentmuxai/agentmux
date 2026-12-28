// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The icon before a link, in a real browser: it keeps with the first word at every width, takes no line height, is not
 * part of the copied text, and is absent from a name that does not resolve. jsdom has no layout, so this compiles the
 * real stylesheet and measures; it skips, rather than fails, on a machine with no usable browser.
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

// The icon font itself, inline: whether the icon takes no width of its own depends on its glyphs' real widths.
const font = (family: string, weight: number, file: string) =>
    `@font-face{font-family:"${family}";font-weight:${weight};src:url(data:font/woff2;base64,${readFileSync(join(__dirname, "../../../public/fontawesome/webfonts", file), "base64")})}`;
const FONTS = font("Font Awesome 6 Free", 900, "fa-solid-900.woff2") + font("Font Awesome 6 Brands", 400, "fa-brands-400.woff2");
const CSS = FONTS + sass.compile(join(__dirname, "link-icon.scss")).css;
const KINDS = ["agent", "github", "task", "file", "place", "web", "mail", "outside"];
const WORDS = "some words before <a class='link-icon link-icon--github' href='x'>a link of several words</a> after";
const WIDTHS = Array.from({ length: 60 }, (_, i) => 90 + i * 4);

// An agent's link with a known harness is still a link that may be dead, plain or a picture.
const AGENT = 'class="link-icon link-icon--agent" data-harness="claude" href="x"';
const agentCases = [
    `<a ${AGENT.replace('--agent"', '--agent entity-link--dead"')} data-case="dead agent">name</a>`,
    `<a ${AGENT} data-case="agent picture"><img width="16" height="16" alt=""></a>`,
    `<a ${AGENT} data-case="agent media"><span class="am-media-chip">name</span></a>`,
].join(" ");
const boxes = WIDTHS.map((w) => `<div class="box" style="width:${w}px">${WORDS}</div>`).join("");
const cases = ["entity-link--dead", "entity-link--plain"].map((c) => `<a class="link-icon link-icon--file ${c}" data-case="${c}" href="x">name</a>`).join(" ");

const HTML = `<!doctype html><meta charset="utf-8"><style>body{font:14px/20px monospace;margin:0}${CSS}</style>
<body>${boxes}
<div id="cases">${cases} <a class="link-icon link-icon--web" data-case="picture" href="x"><img width="16" height="16" alt=""></a> ${agentCases}</div>
<div id="bare">some words before <a href="x">a link of several words</a> after</div>
<div id="with">${WORDS}</div>
<div id="kinds">${KINDS.map((k) => `<div><a class="link-icon link-icon--${k}" href="x">name</a></div>`).join("")}</div>
<div id="logo"><a class="link-icon link-icon--agent" data-harness="claude" href="x">name</a></div>
<script>
document.fonts.load('14px "Font Awesome 6 Free"', "\\uf544").then(() => document.fonts.load('14px "Font Awesome 6 Brands"', "\\uf09b")).then(() => {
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
// How far past the link's padding its first letter starts: the icon's own width, which should be none.
const widths = {};
for (const a of document.querySelectorAll("#kinds a")) widths[a.classList[1]] = Math.round((firstWord(a).left - a.getBoundingClientRect().left - parseFloat(getComputedStyle(a).paddingLeft)) * 10) / 10;
const logo = document.querySelector("#logo a");
const box = getComputedStyle(logo, "::before");
const em = parseFloat(getComputedStyle(logo).fontSize);
const result = {
  logo: {
    content: box.content,
    position: box.position,
    align: box.verticalAlign,
    // In the link's ems: the box's width, what it takes of the line, and the room the link leaves for it.
    width: parseFloat(box.paddingLeft) / em,
    advance: (parseFloat(box.paddingLeft) + parseFloat(box.marginLeft) + parseFloat(box.marginRight)) / em,
    room: parseFloat(getComputedStyle(logo).paddingLeft) / em,
  },
  split,
  hidden,
  copied: selection.toString(),
  content: getComputedStyle(shown, "::before").content,
  position: getComputedStyle(shown, "::before").position,
  align: getComputedStyle(shown, "::before").verticalAlign,
  widths,
  heights: [document.getElementById("bare").getBoundingClientRect().height, document.getElementById("with").getBoundingClientRect().height],
};
const out = document.createElement("pre"); out.id = "result"; out.textContent = JSON.stringify(result); document.body.appendChild(out);
});
</script>`;

interface Measured {
    split: string[];
    hidden: Record<string, [string, string]>;
    copied: string;
    content: string;
    position: string;
    align: string;
    widths: Record<string, number>;
    heights: [number, number];
    logo: { content: string; position: string; align: string; width: number; advance: number; room: number };
}

describe.skipIf(!BROWSER)("the icon before a link", () => {
    let measured: Measured;
    beforeAll(async () => {
        measured = await measureInBrowser<Measured>(BROWSER!, HTML, { width: 800, height: 600 });
    }, 90_000);

    it("is on the line its first word is on, at every width", () => {
        expect(measured.split).toEqual([]);
    });

    it("takes no width of its own, so it is not underlined and each kind leaves the same gap", () => {
        const off = Object.entries(measured.widths).filter(([, w]) => Math.abs(w) > 0.5);
        expect(Object.keys(measured.widths)).toHaveLength(KINDS.length);
        expect(off).toEqual([]);
    });

    it("sits on the text's baseline, whatever the font, and changes no line's height", () => {
        // In the line, not placed from the top of the text box: a font's ascent does not move it.
        expect(measured.position).toBe("relative");
        expect(measured.align).toBe("baseline");
        expect(measured.content).not.toBe("none");
        expect(measured.heights[1]).toBe(measured.heights[0]);
    });

    it("is a box for a harness's logo where the harness is known, set the same way", () => {
        expect(measured.logo.content).not.toContain("\uf544");
        expect(measured.logo).toMatchObject({ position: "relative", align: "baseline", width: 1, advance: 0, room: 1.25 });
    });

    it("is not part of the copied text", () => {
        expect(measured.copied.trim()).toBe("some words before a link of several words after");
    });

    it("is absent from a name that does not resolve and from a link that is a picture", () => {
        expect(measured.hidden).toEqual({
            "entity-link--dead": ["none", "0px"],
            "entity-link--plain": ["none", "0px"],
            picture: ["none", "0px"],
            "dead agent": ["none", "0px"],
            "agent picture": ["none", "0px"],
            "agent media": ["none", "0px"],
        });
    });
});
