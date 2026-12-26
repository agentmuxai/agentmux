// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The card for a request that goes ahead on its own, measured in a real browser. It says "Starts in 0:22 unless you
 * stop it", so Stop has to be on screen before any scrolling, and no button may cover the headline or the countdown.
 *
 * Compiles the real stylesheets and lays the card out as the pane's request stack does, in each of the two monospace
 * fonts the app bundles for the pane, so what is measured is what people see and not the machine's own font. Skips
 * where there is no usable browser (layout-browser.ts findBrowser).
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const APP = join(__dirname, "..");
const css = [
    join(__dirname, "agent-notice-card.scss"),
    join(APP, "view/agent/pane-requests/pane-requests.scss"),
    join(APP, "element/ui/prompt-frame.scss"),
    join(APP, "element/ui/ui.scss"),
]
    .map((f) => sass.compile(f, { loadPaths: [APP] }).css)
    .join("\n");

const TOKENS = `:root{
  --main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#444;--modal-bg-color:#1c1c1c;
  --main-bg-color:#111;--hover-bg-color:#333;--error-text-color:#eb755d;--font-sans:Arial,sans-serif;--text-2xs:10px;
  --text-xs:11px;--text-sm:12px;--text-base:13px;--text-md:14px;--font-weight-medium:500;--leading-tight:1.2;
  --space-0-5:2px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;--radius-sm:0;--radius-md:0;
  --ui-font-size:12px;--ui-font-weight:500;--ui-pad-y:4px;--ui-pad-x:12px;--ui-gap:6px;--ui-height:26px;--ui-icon-size:12px;
}
body{margin:0;background:#000;color:#ddd;font:13px Arial,sans-serif}
/* The agent pane's size and line height; its font is one of FONTS. */
.view{font-size:15px;line-height:1.35}
.case{margin:0 0 8px;overflow:hidden}`;

/** The pane's monospace family by default, and under the Omarchy skin (tailwindsetup.css, themes/omarchy/_skin.scss). */
const FONTS = [
    { key: "hack", family: "Hack", file: "hacknerdmono" },
    { key: "jetbrains", family: "JetBrains Mono NL", file: "jetbrainsmononl" },
];

const face = (family: string, file: string, weight: number) => {
    const bytes = readFileSync(join(APP, "../../public/fonts", `${file}.woff2`)).toString("base64");
    return `@font-face{font-family:"${family}";font-weight:${weight};src:url(data:font/woff2;base64,${bytes}) format("woff2")}`;
};
const FACES = FONTS.map(
    (f) =>
        face(f.family, `${f.file}-regular`, 400) +
        face(f.family, `${f.file}-bold`, 700) +
        `.view.${f.key},.view.${f.key} button{font-family:"${f.family}"}`
).join("\n");

/** Pane sizes in px: a tall narrow pane, the short one of the Linux look (40% of it is a 130 px card), and a wide one. */
const CASES = [
    { id: "narrow-tall", width: 237, height: 741 },
    { id: "narrow-short", width: 237, height: 325 },
    { id: "wide", width: 600, height: 741 },
    // Wider than the narrow layout's 280 px, in a pane so short that the card is about 104 px.
    { id: "wide-short", width: 345, height: 260 },
    // Narrow and low at once: 60% of it is less than the 11rem a shorter wide pane gets, and the headline wraps most.
    { id: "narrow-low", width: 237, height: 240, longName: true },
    // The two short ones as the app has them: the working line, the status rows and the composer under the card.
    { id: "wide-short-rows", width: 345, height: 260, longName: true, below: 98 },
    { id: "narrow-low-rows", width: 237, height: 240, longName: true, below: 98 },
    // So low that the card holds Stop and the start of the headline: a 237x240 pane without its title bar, under the
    // rows a finished turn adds, and the same pane at 150% app zoom.
    { id: "narrow-very-low", width: 237, height: 206, longName: true, below: 122, low: true },
    { id: "narrow-very-low-zoomed", width: 237, height: 189, longName: true, below: 114, low: true, zoom: 1.5 },
    // Too narrow for the three buttons on one row, and tall enough for them on more: the text scrolls, not the buttons.
    { id: "middling", width: 420, height: 741, allButtons: true },
    { id: "middling-zoomed", width: 640, height: 900, zoom: 1.5, allButtons: true },
    { id: "middling-narrowest", width: 315, height: 741, longName: true, allButtons: true },
    // 40% of it is under 11rem, which is what the card gets then.
    { id: "middling-low", width: 420, height: 400, always: "web-frontend", allButtons: true },
    { id: "middling-widest", width: 580, height: 400, always: "web-frontend", allButtons: true },
    { id: "middling-long-name", width: 420, height: 741, longName: true, always: "web-frontend-for-the-preview-docs-site", allButtons: true },
    // An answer that srv refused: why is on screen too, however little of the text is.
    { id: "middling-error", width: 420, height: 440, always: "web-frontend", error: true },
    { id: "narrow-error", width: 237, height: 741, error: true },
    { id: "middling-question", width: 420, height: 741, question: true, allButtons: true },
];

const button = (label: string, cls = "") => `<button type="button" class="ui-button ${cls}"><span>${label}</span></button>`;

function pane(font: string, id: string, width: number, height: number, question = false, longName = question, below = 60, zoom = 1, always = "opener", error = false): string {
    // A question open beside it shares the stack; its own layout is AgentQuestionPanel.layout.test.ts's.
    const asking = question ? `<div class="agent-question-panel" style="flex:0 0 121px;overflow:hidden"></div>` : "";
    return `<div class="case" style="width:${width}px;height:${height}px"><div id="${font}-${id}" class="view ${font}" style="width:${width}px;height:${height}px;display:flex;flex-direction:column;overflow:hidden;container-type:inline-size;container-name:agent-pane">
<div style="flex:1 1 auto;min-height:0;background:#181818"></div>
<div class="agent-request-stack" style="zoom:${zoom}">${asking}<div class="pane-request-dock">
<section class="agent-notice-card" data-prompt-class="permit">
<div class="prompt-frame__head"><span class="prompt-frame__label">Allow</span></div>
<h3 class="agent-notice-title">opener is starting a new agent, made-up-helper${longName ? "-for-the-preview-docs" : ""}</h3>
<p class="agent-notice-deadline"><b>Starts in 0:22</b> unless you stop it.</p>
<div class="agent-notice-bar"><div class="agent-notice-bar-fill" style="width:70%"></div></div>
<div class="agent-notice-body"><p>Camper starts in a new tab with the folder and account it had last time, and reads the task below first.</p><p>It runs as its own agent, with its own tools and its own sign-in, until you stop it or it finishes. You can watch it in the new tab.</p><p class="agent-notice-quote">"Finish the toolchain pane's pack list and send me the head when it is pushed."</p></div>
${error ? `<div class="agent-notice-error settings-config-error" role="alert">The request was answered in another window.</div>` : ""}<div class="agent-notice-actions"><div class="agent-notice-pinned"><div class="agent-notice-stop">${button('Stop it <span class="agent-notice-stop-time" aria-hidden="true">0:22</span>')}</div>${button("Start now", "agent-notice-now")}</div>${button(`Always allow ${always} to start agents`, "agent-notice-always")}</div>
</section></div></div>
<div style="flex:none;height:${question ? 78 : 0}px"></div><div class="composer" style="flex:none;height:${below}px"></div></div></div>`;
}

const MEASURE = `
// The share of an element's height that is inside every box that clips or scrolls it.
const shown = (el) => {
  const r = el.getBoundingClientRect();
  let top = r.top, bottom = r.bottom;
  for (let p = el.parentElement; p; p = p.parentElement) {
    if (getComputedStyle(p).overflowY === 'visible') continue;
    const b = p.getBoundingClientRect();
    top = Math.max(top, b.top); bottom = Math.min(bottom, b.bottom);
  }
  return Math.max(0, bottom - top) / r.height;
};
const over = (a, b) => {
  const x = a.getBoundingClientRect(), y = b.getBoundingClientRect();
  return Math.max(0, Math.min(x.bottom, y.bottom) - Math.max(x.top, y.top));
};
// What is painted at a point just above or below Stop: its own row or the card, never the card's text.
const at = (card, x, y) => {
  card.scrollIntoView({ block: 'center' });
  const el = document.elementFromPoint(x, y());
  return el && el.closest('.agent-notice-title, .agent-notice-deadline, .agent-notice-body') ? 'text' : 'clear';
};
const firstLine = (el) => { const r = document.createRange(); r.selectNodeContents(el); return r.getClientRects()[0]; };
const rectOf = (el, words) => {
  const text = el.firstChild, at = words.exec(text.data), r = document.createRange();
  r.setStart(text, at.index); r.setEnd(text, at.index + at[0].length);
  return r.getBoundingClientRect();
};
const result = {};
for (const view of document.querySelectorAll('.view')) {
  const q = (s) => view.querySelector(s);
  const card = q('.agent-notice-card');
  const buttons = [...card.querySelectorAll('button')];
  const title = q('.agent-notice-title');
  const deadline = q('.agent-notice-deadline');
  result[view.id] = {
    fontLoaded: document.fonts.check('15px ' + getComputedStyle(view).fontFamily),
    cardHeight: card.getBoundingClientRect().height,
    title: shown(title),
    deadline: shown(deadline),
    body: shown(q('.agent-notice-body p')),
    buttons: buttons.map(shown),
    // Stop is pinned: how far it lies over another button (not one beside it).
    stopOverButtons: Math.max(...buttons.slice(1).map((b) => (b.getBoundingClientRect().left < buttons[0].getBoundingClientRect().right ? over(buttons[0], b) : 0))),
    above: at(card, buttons[0].getBoundingClientRect().left + 20, () => buttons[0].getBoundingClientRect().top - 2),
    below: at(card, buttons[0].getBoundingClientRect().left + 20, () => buttons[0].getBoundingClientRect().bottom + 2),
    // How far the countdown's first line reaches under Stop's row (0: the line is whole).
    countdownCut: Math.max(0, firstLine(deadline).bottom - q('.agent-notice-stop').getBoundingClientRect().top),
    // The running time on Stop, and what is started, as far as it is above Stop's row.
    stopTime: getComputedStyle(q('.agent-notice-stop-time')).display === 'none' ? 0 : shown(q('.agent-notice-stop-time')),
    nameAboveStop: q('.agent-notice-stop').getBoundingClientRect().top - rectOf(title, /made-up-helper/).bottom,
    firstLineAboveStop: q('.agent-notice-stop').getBoundingClientRect().top - firstLine(title).bottom,
    // With Stop's row stuck: how far the row stops short of the card's inside edge.
    underRow: card.getBoundingClientRect().bottom - card.clientTop - q('.agent-notice-stop').getBoundingClientRect().bottom,
    covered: Math.max(...buttons.flatMap((b) => [over(b, title), over(b, deadline)])),
    titleCovered: over(buttons[0], title),
    countdownCovered: over(buttons[0], deadline),
    error: q('[role=alert]') ? Math.min(shown(q('[role=alert]')), over(buttons[0], q('[role=alert]')) > 0 ? 0 : 1) : null,
    // The buttons as they are drawn, row by row: the order Tab should go in where the card is one column of them.
    drawn: [...buttons].sort((a, b) => { const x = a.getBoundingClientRect(), y = b.getBoundingClientRect(); return Math.abs(x.top - y.top) > 4 ? x.top - y.top : x.left - y.left; }).map((b) => buttons.indexOf(b)).join(''),
    pastRight: Math.max(...buttons.map((b) => b.getBoundingClientRect().right)) - card.getBoundingClientRect().right,
    composerBelowPane: q('.composer').getBoundingClientRect().bottom - view.getBoundingClientRect().bottom,
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    fontLoaded: boolean;
    cardHeight: number;
    title: number;
    deadline: number;
    body: number;
    buttons: number[];
    stopOverButtons: number;
    covered: number;
    countdownCovered: number;
    titleCovered: number;
    above: string;
    below: string;
    countdownCut: number;
    stopTime: number;
    nameAboveStop: number;
    firstLineAboveStop: number;
    underRow: number;
    error: number | null;
    drawn: string;
    pastRight: number;
    composerBelowPane: number;
}

let measured: Record<string, Measured> = {};

if (BROWSER) beforeAll(async () => {
    const html = FONTS.map(
        (f) => CASES.map((c) => pane(f.key, c.id, c.width, c.height, c.question, c.longName, c.below, c.zoom, c.always, c.error)).join("") + pane(f.key, "with-question", 237, 361, true)
    ).join("");
    // Measured once the fonts are in, and each says whether it is: a fallback would measure the machine's font.
    const load = JSON.stringify(FONTS.flatMap((f) => [`15px "${f.family}"`, `bold 15px "${f.family}"`]));
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${FACES}\n${css}</style>${html}<script>window.addEventListener("load",async()=>{
  await Promise.all(${load}.map((f) => document.fonts.load(f))); await document.fonts.ready;
${MEASURE}})</script>`,
        { width: 800, height: 4000 }
    );
}, 90_000);

describe.skipIf(!BROWSER).each(FONTS)("the notice card with a countdown, in $family", ({ key }) => {
    const of = (id: string) => measured[`${key}-${id}`];

    it("is measured in that font", () => {
        expect(of("wide").fontLoaded, JSON.stringify(of("wide"))).toBe(true);
    });

    for (const c of CASES.filter((c) => !c.low)) {
        it(`${c.id}: the headline, the countdown and Stop are on screen before any scrolling, uncovered`, () => {
            const m = of(c.id);
            const seen = JSON.stringify(m);
            expect(m.title, seen).toBeGreaterThan(0.99);
            expect(m.deadline, seen).toBeGreaterThan(0.99);
            expect(m.buttons[0], seen).toBeGreaterThan(0.99);
            expect(m.covered, seen).toBeLessThanOrEqual(1);
            expect(m.pastRight, seen).toBeLessThanOrEqual(1);
            expect(m.composerBelowPane, seen).toBeLessThanOrEqual(1);
            expect([m.above, m.below], seen).toEqual(["clear", "clear"]);
        });
    }

    for (const c of CASES.filter((c) => c.low)) {
        it(`${c.id}: Stop and the running time are on screen before any scrolling`, () => {
            const m = of(c.id);
            const seen = JSON.stringify(m);
            expect(m.stopTime, seen).toBeGreaterThan(0.99);
            expect(m.buttons[0], seen).toBeGreaterThan(0.99);
            expect(m.pastRight, seen).toBeLessThanOrEqual(1);
            expect(m.composerBelowPane, seen).toBeLessThanOrEqual(1);
        });
    }

    for (const c of CASES.filter((c) => c.allButtons)) {
        it(`${c.id}: all three buttons and the start of the text are on screen before any scrolling`, () => {
            const m = of(c.id);
            const seen = JSON.stringify(m);
            expect(Math.min(...m.buttons), seen).toBeGreaterThan(0.99);
            expect(m.stopOverButtons, seen).toBeLessThanOrEqual(0);
            expect(m.body, seen).toBeGreaterThan(0.3);
        });
    }

    for (const c of CASES.filter((c) => c.error)) {
        it(`${c.id}: why an answer was refused is on screen before any scrolling`, () => {
            const m = of(c.id);
            expect(m.error, JSON.stringify(m)).toBeGreaterThan(0.99);
        });
    }

    for (const id of ["narrow-tall", "middling"]) {
        it(`${id}: the buttons are drawn in the order Tab goes through them`, () => {
            expect(of(id).drawn).toBe("012");
        });
    }

    it("narrow-very-low: the name of what is started is above Stop", () => {
        const m = of("narrow-very-low");
        expect(m.nameAboveStop, JSON.stringify(m)).toBeGreaterThanOrEqual(-1);
    });

    it("narrow-very-low-zoomed: the headline's first line is whole above Stop", () => {
        const m = of("narrow-very-low-zoomed");
        expect(m.firstLineAboveStop, JSON.stringify(m)).toBeGreaterThanOrEqual(-1);
    });

    it("a wide card keeps the time in its sentence alone", () => {
        expect(of("wide").stopTime).toBe(0);
    });

    it("with a question open beside it, Stop is still on screen and the headline uncovered", () => {
        const m = of("with-question");
        const seen = JSON.stringify(m);
        expect(m.title, seen).toBeGreaterThan(0.99);
        expect(m.buttons[0], seen).toBeGreaterThan(0.99);
        expect(m.titleCovered, seen).toBeLessThanOrEqual(1);
        expect([m.above, m.below], seen).toEqual(["clear", "clear"]);
        expect(m.countdownCut, seen).toBeLessThanOrEqual(1);
        expect(Math.abs(m.underRow), seen).toBeLessThanOrEqual(1);
        expect(m.composerBelowPane, seen).toBeLessThanOrEqual(1);
    });

    it("a tall narrow card shows what is being started as well as Stop", () => {
        const m = of("narrow-tall");
        expect(m.body, JSON.stringify(m)).toBeGreaterThan(0.3);
    });
});
