// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A Swarm row's chips, measured in a real browser (#49688): the name and the chips for what the agent is (its seat
 * and the model it runs) flow on the row's own line, and a chip moves to the next line only when the row is too
 * narrow for them — never cut to a stub, and never pushing the row past the pane. The row's other parts (what it
 * used, when it last spoke, its state) stay at its end, one line high. A row with no pane keeps its "No pane" mark.
 *
 * This compiles the real `swarm-view.scss`, `swarm-seats.scss` and the Tag and Pill styles, lays a row's parts out
 * the way `AgentCardHead` does, and measures what is left at each width. It skips, rather than fails, on a machine
 * with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const UI = join(__dirname, "../../element/ui");
const css = [join(__dirname, "swarm-view.scss"), join(__dirname, "swarm-seats.scss"), join(__dirname, "swarm-tags.scss"), join(UI, "tag.scss"), join(UI, "pill.scss")]
    .map((f) => sass.compile(f).css)
    .join("\n");

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#333;
--font-sans:Arial,sans-serif;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--leading-tight:1.2;
--space-1:2px;--space-1-5:3px;--space-2:4px;--radius-full:999px;--radius-sm:3px;--tint-3:#2a2a2a;--success-color:#58c142;
--success-edge:#3a7a2c;--modal-bg-color:#1c1c1c;--highlight-bg-color:#333;--model-sonnet:#497bf8;--model-sonnet-edge:#9ab4fb}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}
.pane{margin:6px 0}`;

/**
 * A row as `AgentCardHead` lays it out: the name and its chips in `.swarm-row-chips`, the rest after it.
 * `parked`: the "No pane" mark. `name`: the agent's name (a long one wraps sooner).
 */
function row(id: string, width: number, parked: boolean, quiet = false, state = "Waiting for an answer", name = "Quill"): string {
    const mark = parked
        ? `<span class="swarm-nopane-slot"><span class="ui-tag ui-tag--chip ui-tag--ok ui-tag--sm">No pane</span></span>`
        : "";
    return `<div class="pane" style="width:${width}px"><div class="swarm-tree" id="${id}"><div class="swarm-agent-row">
<span style="width:16px;flex:none;height:14px"></span>
<span class="swarm-agent-expand-spacer"></span>
<span class="swarm-agent-icon"><i style="display:inline-block;width:14px;height:14px;background:#888"></i></span>
<span class="swarm-row-chips">
<span class="swarm-agent-label">${name}</span>
<span class="swarm-seat-slot"><span class="ui-tag ui-tag--seat-worker ui-tag--xs swarm-seat-badge"><span class="ui-tag-sr">Seat </span>Worker</span></span>
<span class="swarm-lan-slot"><span class="ui-tag ui-tag--neutral ui-tag--xs">LAN</span></span>
<span class="ui-tag-anchor"><span class="ui-tag ui-tag--chip ui-tag--model-sonnet ui-tag--sm swarm-model-tag" tabindex="0"><span class="ui-tag-sr">Model </span><span class="swarm-model-tag__text">Sonnet 5.5</span></span></span>
</span>
${mark}
<span class="swarm-ctx-size">63k</span>
<span class="swarm-last-active">1m ago</span>
<span class="swarm-status-chip" style="display:inline-flex;align-items:center;gap:4px;padding:0 6px;border:1px solid #444;white-space:nowrap"><i style="display:inline-block;width:6px;height:6px;background:#58c142;border-radius:3px"></i><span class="swarm-status-label">${state}</span></span>
${quiet ? `<span class="swarm-quiet">quiet 22 min</span>` : ""}
<span class="swarm-supervisor-chip" style="display:inline-flex;flex:none;gap:2px"><i style="display:inline-block;width:14px;height:14px;background:#777"></i><span class="swarm-supervisor-mode">auto</span></span>
</div></div></div>`;
}

// Every 20 px: where the chips wrap depends on the fonts, so the test sweeps instead of naming one width.
const WIDTHS = Array.from({ length: 20 }, (_, i) => 180 + i * 20);

// Where the "quiet 22 min" note sits beside the name: from the narrowest pane the layout allows up to a wide one.
const QUIET_WIDTHS = [196, 210, 220, 236, 250, 260, 270, 280, 300, 330, 360, 420];

// A long name at a few widths, so the chip line is narrow enough that the chips have to wrap.
const LONG_NAME_WIDTHS = [200, 240, 280, 320];

const MEASURE = `
const fits = (el, whole) => {
  if (!el || getComputedStyle(el).display === 'none') return false;
  const w = whole.getBoundingClientRect();
  if (w.width <= 0) return false;
  // What is seen: the hidden lead word of a tag (.ui-tag-sr, 1px, kept 1px outside by its margin) is not.
  const rects = [...el.childNodes].filter((n) => !(n.nodeType === 1 && n.classList.contains('ui-tag-sr'))).flatMap((n) => { const r = document.createRange(); r.selectNode(n); return [...r.getClientRects()]; }).filter((x) => x.width > 0);
  return rects.length > 0 && rects.every((x) => x.left >= w.left - 0.5 && x.right <= w.right + 0.5 && x.top >= w.top - 0.5 && x.bottom <= w.bottom + 0.5);
};
const wholeText = (el, textEl) => !!el && !!textEl && textEl.scrollWidth <= textEl.clientWidth + 0.5;
const result = {};
for (const tree of document.querySelectorAll('.swarm-tree')) {
  const r = tree.querySelector('.swarm-agent-row');
  const q = (cls) => r.querySelector(cls);
  const name = q('.swarm-agent-label');
  const badge = q('.swarm-seat-slot .swarm-seat-badge');
  const tag = q('.swarm-model-tag');
  const tagText = tag ? tag.querySelector('.swarm-model-tag__text') : null;
  const nr = name.getBoundingClientRect();
  const tr = tag ? tag.getBoundingClientRect() : null;
  const rr = r.getBoundingClientRect();
  result[tree.id] = {
    row: { scrollWidth: r.scrollWidth, clientWidth: r.clientWidth, height: +rr.height.toFixed(1) },
    name: fits(name, name) && name.scrollWidth <= name.clientWidth + 0.5,
    // The model chip, and whether it took a line of its own below the name's (overflowing the row's one line).
    model: !!tag && fits(tagText, tag) && tr.right <= rr.right + 0.5,
    modelWhole: wholeText(tag, tagText),
    wrapped: !!tr && tr.top >= nr.bottom - 1,
    firstLine: +nr.top.toFixed(1),
    seatTop: badge ? +badge.getBoundingClientRect().top.toFixed(1) : null,
    modelTop: tr ? +tr.top.toFixed(1) : null,
    // The chip's own box against its slot: a chip taller or shorter than the slot it fills leaves a band above or
    // below its label (Kanban #49548), where the LAN and OS chips beside it are tight.
    badgeBox: (() => {
      const s = q('.swarm-seat-slot');
      if (!badge || !s) return null;
      const sb = s.getBoundingClientRect(), bb = badge.getBoundingClientRect();
      return { top: +(bb.top - sb.top).toFixed(1), bottom: +(sb.bottom - bb.bottom).toFixed(1), h: +bb.height.toFixed(1), slotH: +sb.height.toFixed(1) };
    })(),
    // The LAN chip beside it, the one the operator says reads right: same size, same height (Kanban #49548).
    lanH: (() => {
      const t = q('.swarm-lan-slot .ui-tag');
      return t ? +t.getBoundingClientRect().height.toFixed(1) : 0;
    })(),
    seatVisible: fits(badge, q('.swarm-seat-slot')) && badge.scrollWidth <= badge.clientWidth + 0.5,
    note: fits(q('.swarm-quiet'), q('.swarm-quiet')) && q('.swarm-quiet').scrollWidth <= q('.swarm-quiet').clientWidth + 0.5,
    mark: fits(q('.swarm-nopane-slot .ui-tag'), q('.swarm-nopane-slot')),
    markVisibleWidth: (() => { const t = q('.swarm-nopane-slot .ui-tag'), s = q('.swarm-nopane-slot'); if (!t) return 0; const a = t.getBoundingClientRect(), b = s.getBoundingClientRect(); const left = Math.max(a.left, b.left), right = Math.min(a.right, b.right), top = Math.max(a.top, b.top), bottom = Math.min(a.bottom, b.bottom); return right > left && bottom > top ? Math.round(right - left) : 0; })(),
    markWidth: (() => { const t = q('.swarm-nopane-slot .ui-tag'); return t ? Math.round(t.getBoundingClientRect().width) : 0; })(),
    ctx: fits(q('.swarm-ctx-size'), q('.swarm-ctx-size')) && q('.swarm-ctx-size').getBoundingClientRect().width > 8,
    age: fits(q('.swarm-last-active'), q('.swarm-last-active')) && q('.swarm-last-active').getBoundingClientRect().width > 8,
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    row: { scrollWidth: number; clientWidth: number; height: number };
    name: boolean;
    model: boolean;
    modelWhole: boolean;
    wrapped: boolean;
    firstLine: number;
    seatTop: number | null;
    modelTop: number | null;
    badgeBox: { top: number; bottom: number; h: number; slotH: number } | null;
    lanH: number;
    seatVisible: boolean;
    note: boolean;
    mark: boolean;
    markVisibleWidth: number;
    markWidth: number;
    age: boolean;
    ctx: boolean;
}

let measured: Record<string, Measured> = {};

beforeAll(async () => {
    if (!BROWSER) return;
    const html = [
        ...WIDTHS.flatMap((w) => [row(`plain-${w}`, w, false), row(`parked-${w}`, w, true)]),
        ...QUIET_WIDTHS.flatMap((w) => [row(`nonote-${w}`, w, false, false, "idle"), row(`note-${w}`, w, false, true, "idle")]),
        ...LONG_NAME_WIDTHS.flatMap((w) => [row(`long-${w}`, w, false, false, "idle", "Quillmaster-9")]),
    ].join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${html}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 700, height: 4000 }
    );
    if (process.env.SWARM_DEBUG) console.log("MEASURED " + JSON.stringify(measured));
}, 90_000);

describe.skipIf(!BROWSER)("Swarm row chips", () => {
    it("puts the name and its chips on one line when there is room", () => {
        for (const w of [540, 560]) {
            const m = measured[`parked-${w}`];
            expect(m.wrapped, `chips wrapped at ${w}px: ${JSON.stringify(m)}`).toBe(false);
            expect(m.name, `name at ${w}px`).toBe(true);
            expect(m.seatVisible, `seat chip at ${w}px`).toBe(true);
            expect(m.model, `model chip at ${w}px`).toBe(true);
            expect(m.ctx, `context size at ${w}px`).toBe(true);
            expect(m.age, `age at ${w}px`).toBe(true);
            expect(m.row.height, `row height at ${w}px`).toBeCloseTo(36, 0);
        }
    });

    it("moves a chip to the next line only when the row is too narrow, and the row grows to take it", () => {
        const wrapped = WIDTHS.filter((w) => measured[`plain-${w}`].wrapped);
        const oneLine = WIDTHS.filter((w) => !measured[`plain-${w}`].wrapped);
        // Both states exist: a wide pane keeps the chips inline, a narrower one wraps them.
        expect(oneLine.length, `every width wraps: ${JSON.stringify(WIDTHS)}`).toBeGreaterThan(0);
        expect(wrapped.length, `no width wraps the chips: ${JSON.stringify(oneLine)}`).toBeGreaterThan(0);
        // A row is never shorter than its one line; when the chips take more lines than fit it, it grows.
        for (const w of WIDTHS) {
            const m = measured[`plain-${w}`];
            if (m.wrapped) expect(m.row.height, `wrapped row at ${w}px taller than its content: ${JSON.stringify(m.row)}`).toBeGreaterThanOrEqual(36);
            else expect(m.row.height, `one-line row at ${w}px grew: ${JSON.stringify(m.row)}`).toBeCloseTo(36, 0);
        }
        // Nothing wider than the pane, wrapped or not.
        for (const w of WIDTHS) {
            for (const key of [`plain-${w}`, `parked-${w}`]) {
                expect(measured[key].row.scrollWidth, key).toBeLessThanOrEqual(measured[key].row.clientWidth + 1);
            }
        }
    });

    it("wraps a long name's chips at a width that still fits a short name's", () => {
        const at = LONG_NAME_WIDTHS.filter((w) => measured[`long-${w}`].wrapped);
        expect(at.length, `no long-name width wraps: ${JSON.stringify(LONG_NAME_WIDTHS.map((w) => measured[`long-${w}`]))}`).toBeGreaterThan(0);
        // And the name itself is still whole there: the chips gave way, not the name.
        for (const w of at) expect(measured[`long-${w}`].name, `long name at ${w}px`).toBe(true);
    });

    it("shows every chip whole, never a cut stub of it", () => {
        for (const w of WIDTHS) {
            for (const key of [`plain-${w}`, `parked-${w}`]) {
                const m = measured[key];
                expect(m.seatVisible, `seat cut at ${w}px: ${JSON.stringify(m)}`).toBe(true);
                expect(m.modelWhole, `model cut at ${w}px: ${JSON.stringify(m)}`).toBe(true);
            }
        }
        for (const w of LONG_NAME_WIDTHS) {
            expect(measured[`long-${w}`].modelWhole, `long model cut at ${w}px`).toBe(true);
        }
    });

    it("shows the No pane mark whole or not at all, never a cut stub of it", () => {
        for (const w of WIDTHS) {
            const m = measured[`parked-${w}`];
            if (m.markWidth > 0) {
                const whole = m.markVisibleWidth >= m.markWidth - 1;
                expect(whole || m.markVisibleWidth === 0, `mark cut to ${m.markVisibleWidth} of ${m.markWidth} px at ${w}px`).toBe(true);
            }
        }
    });

    it("makes the role chip fill its slot, with no band above or below it", () => {
        for (const w of WIDTHS) {
            const m = measured[`parked-${w}`];
            if (!m.badgeBox) continue;
            expect(Math.abs(m.badgeBox.top), `band above the chip at ${w}px: ${JSON.stringify(m.badgeBox)}`).toBeLessThanOrEqual(1);
            expect(Math.abs(m.badgeBox.bottom), `band below the chip at ${w}px: ${JSON.stringify(m.badgeBox)}`).toBeLessThanOrEqual(1);
        }
    });

    it("draws the role chip the LAN chip's height, not stretched by its slot", () => {
        // A slot taller than the chip stretches the pill to the slot's height: the box (its wash and outline) is
        // then taller than the LAN chip beside it, which reads as padding above and below the words (Kanban #49548).
        for (const w of WIDTHS) {
            const m = measured[`parked-${w}`];
            if (!m.badgeBox || !m.lanH) continue;
            expect(m.badgeBox.h, `role chip ${m.badgeBox.h}px beside the LAN chip's ${m.lanH}px at ${w}px`).toBeCloseTo(m.lanH, 1);
        }
    });

    it("keeps the name whole: the chips wrap rather than the name giving way", () => {
        for (const w of WIDTHS) {
            for (const key of [`plain-${w}`, `parked-${w}`]) {
                expect(measured[key].name, `name at ${key}: ${JSON.stringify(measured[key])}`).toBe(true);
            }
        }
        for (const w of LONG_NAME_WIDTHS) {
            expect(measured[`long-${w}`].name, `long name at ${w}px`).toBe(true);
        }
    });

    it("shows the quiet note whole or not at all, and never at the name's cost", () => {
        for (const w of QUIET_WIDTHS) {
            const without = measured[`nonote-${w}`];
            const m = measured[`note-${w}`];
            expect(m.name, `name with the note at ${w}px: ${JSON.stringify(m)}`).toBe(without.name);
            if (m.note) expect(m.name, `note shown but the name is cut at ${w}px`).toBe(true);
        }
    });

    it("never grows past the pane", () => {
        for (const w of WIDTHS) {
            for (const key of [`plain-${w}`, `parked-${w}`]) {
                expect(measured[key].row.scrollWidth, key).toBeLessThanOrEqual(measured[key].row.clientWidth + 1);
            }
        }
        for (const w of LONG_NAME_WIDTHS) {
            expect(measured[`long-${w}`].row.scrollWidth, `long-${w}`).toBeLessThanOrEqual(measured[`long-${w}`].row.clientWidth + 1);
        }
    });
});
