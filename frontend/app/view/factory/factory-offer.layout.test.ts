// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The first-run factory offer fits at most 60% of its pane, keeps the title and both links in
 * view, lets the type list take the rest and scroll, and leaves room for the board or the
 * New-tab tiles under it in a short pane, at 200% zoom, and at 168px width with a long word.
 * Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const offerCss = sass.compile(join(__dirname, "factory-offer.scss")).css;
const optionsCss = sass.compile(join(__dirname, "factory-template-options.scss")).css;

const TOKENS = `:root{
  --main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#444;
  --main-bg-color:#111;--radius-sm:0;--leading-tight:1.2;--text-xs:11px;--text-sm:12px;
  --space-1:4px;--space-2:8px;--space-3:12px;--space-1-5:6px;
}
*{box-sizing:border-box} body{margin:0;background:#000;color:#ddd;font:13px Arial,sans-serif}
.pane{box-sizing:border-box;overflow:hidden}
.kanban-pane{display:flex;flex-direction:column;width:100%;height:100%;min-width:0;min-height:0;overflow:hidden}
.kanban-container{flex:1 1 0;min-height:0;background:#123}
.shortcuts-view{width:100%;height:100%;display:flex;overflow:hidden}
.shortcuts-body{flex:1 1 auto;min-width:0;min-height:0;display:flex;flex-direction:column;overflow:hidden}
.shortcuts-scroll{flex:1 1 0;min-height:0;background:#123}
.ui-button--link{min-height:0;padding:0;border:0;background:transparent;color:inherit;font:inherit;
  line-height:var(--leading-tight);text-decoration:underline dotted;text-underline-offset:2px;cursor:pointer;white-space:nowrap}
.ui-button{display:inline-flex;align-items:center}
.factory-template-option{display:flex;flex-direction:column;align-items:flex-start;gap:var(--space-1);
  width:100%;height:auto;padding:var(--space-2);border:1px solid var(--border-color);border-radius:var(--radius-sm);
  background:var(--main-bg-color);color:inherit;font:inherit;text-align:start;white-space:normal;cursor:pointer}
.factory-template-option__name{display:flex;align-self:stretch;flex-wrap:wrap;align-items:center;gap:var(--space-2);
  font-weight:600;min-width:0;max-width:100%;white-space:normal;overflow-wrap:anywhere}
.factory-template-option__purpose{color:var(--secondary-text-color);min-width:0;white-space:normal;overflow-wrap:anywhere}
.factory-template-option__meta{color:var(--secondary-text-color);min-width:0;white-space:normal;overflow-wrap:anywhere}`;

function typesMarkup(): string {
    return Array.from({ length: 6 }, (_, i) => {
        const name = i === 0 ? "Research-and-Documentation-Workflow" : ["Software", "Research", "Docs", "Support", "Personal", "Blank"][i];
        return `<button class="factory-template-option" aria-label="${name}"><span class="factory-template-option__name">${name}</span><span class="factory-template-option__purpose">A purpose that wraps cleanly in a narrow card and stays readable.</span><span class="factory-template-option__meta">Idea → Done · 2 gates</span></button>`;
    }).join("");
}

function cardMarkup(agent: "ready" | "stopped" = "ready"): string {
    const stopped = agent === "stopped"
        ? `<p class="factory-offer__stopped">No agent is running. Start one, then pick a type.</p>
  <button class="ui-button ui-button--link">Start an agent</button>`
        : "";
    return `<section class="factory-offer" data-agent="${agent}" data-mode="card" aria-label="Set up a factory">
  <h3 class="factory-offer__title">Set up a factory</h3>
  <p class="factory-offer__line">A factory is a board where agents hand work from idea to done, with checks along the way</p>
  <div class="factory-offer__types"><div class="factory-template-options" role="group">${typesMarkup()}</div></div>
  ${stopped}
  <div class="factory-offer__links">
    <a class="factory-offer__docs" href="#docs">What's a factory?</a>
    <button class="ui-button ui-button--link">Not now</button>
  </div>
</section>`;
}

function kanbanCase(id: string, width: number, height: number, zoom = 1, agent: "ready" | "stopped" = "ready"): string {
    return `<div class="pane" id="${id}" style="width:${width}px;height:${height}px;position:relative">
  <div class="kanban-pane" style="zoom:${zoom}">${cardMarkup(agent)}<div class="kanban-container" data-board></div></div>
</div>`;
}

function shortcutsCase(id: string, width: number, height: number, zoom = 1, agent: "ready" | "stopped" = "ready"): string {
    return `<div class="pane" id="${id}" style="width:${width}px;height:${height}px;position:relative">
  <div class="shortcuts-view" style="zoom:${zoom}"><div class="shortcuts-body">${cardMarkup(agent)}<div class="shortcuts-top"></div><div class="shortcuts-scroll" data-board></div></div></div>
</div>`;
}

const CASES = {
    normal: { w: 900, h: 640, kind: "kanban", zoom: 1, agent: "ready" },
    short: { w: 347, h: 387, kind: "kanban", zoom: 1, agent: "ready" },
    narrow: { w: 168, h: 640, kind: "kanban", zoom: 1, agent: "ready" },
    tiny: { w: 173, h: 193, kind: "kanban", zoom: 1, agent: "ready" },
    zoom2: { w: 347, h: 387, kind: "kanban", zoom: 2, agent: "ready" },
    stoppedTiny: { w: 173, h: 193, kind: "kanban", zoom: 1, agent: "stopped" },
    stoppedShort: { w: 347, h: 387, kind: "kanban", zoom: 1, agent: "stopped" },
    narrowTall: { w: 168, h: 619, kind: "kanban", zoom: 1, agent: "ready" },
    narrowTallZoom2: { w: 168, h: 619, kind: "kanban", zoom: 2, agent: "ready" },
    narrowShort: { w: 168, h: 387, kind: "kanban", zoom: 1, agent: "ready" },
    narrowShortZoom2: { w: 168, h: 387, kind: "kanban", zoom: 2, agent: "ready" },
    stoppedNarrowShort: { w: 168, h: 387, kind: "kanban", zoom: 1, agent: "stopped" },
    stoppedNarrowTallZoom2: { w: 168, h: 619, kind: "kanban", zoom: 2, agent: "stopped" },
    stoppedMedium: { w: 347, h: 300, kind: "kanban", zoom: 1, agent: "stopped" },
    stoppedShortZoom2: { w: 347, h: 387, kind: "kanban", zoom: 2, agent: "stopped" },
    shortcuts: { w: 347, h: 387, kind: "shortcuts", zoom: 1, agent: "ready" },
    shortcutsTiny: { w: 173, h: 193, kind: "shortcuts", zoom: 1, agent: "ready" },
} as const;

type CaseName = keyof typeof CASES;
type Measured = {
    ratio: number;
    boardRatio: number;
    titleIn: boolean;
    docsIn: boolean;
    notNowIn: boolean;
    startIn: boolean;
    typesHeight: number;
    typesScrolls: boolean;
    cardScrolls: boolean;
    cardOverflowX: number;
    typesOverflowX: number;
    linksOverflowX: number;
    compact: boolean;
    lineShown: boolean;
    overlap: boolean;
};

const MEASURE = `
const within = (child, box) => child.width > 0 && child.height > 0 && child.left >= box.left - 1 && child.right <= box.right + 1 && child.top >= box.top - 1 && child.bottom <= box.bottom + 1;
const measure = (id) => {
  const pane = document.getElementById(id);
  const card = pane.querySelector(".factory-offer");
  const parent = card.parentElement;
  const short = parent.clientHeight > 0 && parent.clientHeight < 280;
  const list = card.querySelector(".factory-offer__types");
  const hasList = card.querySelector(".factory-template-options") !== null;
  if (
    short ||
    card.scrollHeight > card.clientHeight + 1 ||
    card.scrollWidth > card.clientWidth + 1 ||
    (hasList && list && list.clientHeight < 48)
  ) {
    card.setAttribute("data-compact", "true");
  }
  const pr = pane.getBoundingClientRect();
  const cr = card.getBoundingClientRect();
  const title = card.querySelector(".factory-offer__title");
  const line = card.querySelector(".factory-offer__line");
  const types = card.querySelector(".factory-offer__types");
  const docs = card.querySelector(".factory-offer__docs");
  const notNow = card.querySelector(".factory-offer__links .ui-button--link");
  const start = card.querySelector(":scope > .ui-button--link");
  const board = pane.querySelector("[data-board]");
  const tr = types.getBoundingClientRect();
  const lr = card.querySelector(".factory-offer__links").getBoundingClientRect();
  return {
    ratio: cr.height / pr.height,
    boardRatio: board.getBoundingClientRect().height / pr.height,
    titleIn: within(title.getBoundingClientRect(), cr),
    docsIn: within(docs.getBoundingClientRect(), cr),
    notNowIn: within(notNow.getBoundingClientRect(), cr),
    startIn: start ? within(start.getBoundingClientRect(), cr) : true,
    typesHeight: tr.height,
    typesScrolls: types.scrollHeight > types.clientHeight + 1,
    cardScrolls: card.scrollHeight > card.clientHeight + 1,
    cardOverflowX: card.scrollWidth - card.clientWidth,
    typesOverflowX: types.scrollWidth - types.clientWidth,
    linksOverflowX: card.querySelector(".factory-offer__links").scrollWidth - card.querySelector(".factory-offer__links").clientWidth,
    compact: card.hasAttribute("data-compact"),
    lineShown: line.getBoundingClientRect().height > 0,
    overlap: tr.bottom > lr.top + 1 || lr.bottom > cr.bottom + 1,
  };
};
const results = {};
for (const id of ${JSON.stringify(Object.keys(CASES))}) results[id] = measure("case-" + id);
const out = document.createElement("pre");
out.id = "result";
out.textContent = JSON.stringify(results);
document.body.appendChild(out);
`;

let measured: Record<CaseName, Measured>;

beforeAll(async () => {
    if (!BROWSER) return;
    const panes = Object.entries(CASES)
        .map(([name, c]) => (c.kind === "kanban" ? kanbanCase(`case-${name}`, c.w, c.h, c.zoom, c.agent) : shortcutsCase(`case-${name}`, c.w, c.h, c.zoom, c.agent)))
        .join("\n");
    const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${offerCss}\n${optionsCss}</style>${panes}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
    measured = await measureInBrowser(BROWSER, html, { width: 1100, height: 900 });
}, 90_000);

describe("the factory offer inside its pane", () => {
    it("caps the card near 60% of the pane and leaves the board at least 40%", () => {
        if (!BROWSER) return;
        for (const name of Object.keys(CASES) as CaseName[]) {
            const m = measured[name];
            expect(m.ratio, `${name} card ratio`).toBeLessThanOrEqual(0.61);
            expect(m.boardRatio, `${name} board ratio`).toBeGreaterThanOrEqual(0.39);
        }
    });

    it("keeps the title, docs link and Not now visible inside the card, and the list scrolls on its own", () => {
        if (!BROWSER) return;
        for (const name of Object.keys(CASES) as CaseName[]) {
            const m = measured[name];
            expect(m.titleIn, `${name} title`).toBe(true);
            expect(m.docsIn, `${name} docs`).toBe(true);
            expect(m.notNowIn, `${name} Not now`).toBe(true);
            expect(m.startIn, `${name} Start an agent`).toBe(true);
            expect(m.cardScrolls, `${name} card scrolls`).toBe(false);
            expect(m.overlap, `${name} overlap`).toBe(false);
            expect(m.typesHeight, `${name} list height`).toBeGreaterThan(0);
            expect(m.typesScrolls, `${name} list scrolls`).toBe(true);
        }
    });

    it("drops the line in the tiny pane so the controls fit", () => {
        if (!BROWSER) return;
        expect(measured.tiny.compact).toBe(true);
        expect(measured.tiny.lineShown).toBe(false);
        expect(measured.stoppedTiny.compact).toBe(true);
        expect(measured.stoppedShort.lineShown).toBe(true);
        expect(measured.narrowTallZoom2.compact).toBe(true);
        expect(measured.narrowTallZoom2.lineShown).toBe(false);
        expect(measured.narrowTall.lineShown).toBe(true);
        expect(measured.stoppedNarrowShort.compact).toBe(true);
        expect(measured.stoppedShortZoom2.compact).toBe(true);
        expect(measured.shortcutsTiny.compact).toBe(true);
        expect(measured.shortcutsTiny.lineShown).toBe(false);
        expect(measured.short.lineShown).toBe(true);
    });

    it("has no sideways overflow, including a long word at 168px width", () => {
        if (!BROWSER) return;
        for (const name of Object.keys(CASES) as CaseName[]) {
            const m = measured[name];
            expect(m.cardOverflowX, `${name} card overflow`).toBeLessThanOrEqual(1);
            expect(m.typesOverflowX, `${name} list overflow`).toBeLessThanOrEqual(1);
            expect(m.linksOverflowX, `${name} links overflow`).toBeLessThanOrEqual(1);
        }
    });
});
