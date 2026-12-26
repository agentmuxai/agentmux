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
--success-edge:#3a7a2c;--modal-bg-color:#1c1c1c;--highlight-bg-color:#333;--model-sonnet:#497bf8;--model-sonnet-edge:#9ab4fb;
--warning-text-color:#e8a33d;--warning-color:#e8a33d}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}
.swarm-supervisor-chip{display:inline-flex;align-items:center;gap:2px}
.pane{margin:6px 0}`;

type UnavailableKind = "quota" | "route" | "signed_out";
const UNAVAILABLE_KINDS: readonly UnavailableKind[] = ["quota", "route", "signed_out"];

/** The "agent can't run" chip (swarm-row-notes.tsx), and for out-of-quota its Check now button. */
function unavailableState(kind: UnavailableKind): string {
    const text = kind === "quota" ? "Out of quota · until Sun 7 PM" : kind === "route" ? "Route out of credits" : "Signed out";
    const check =
        kind === "quota"
            ? `<span class="ui-tooltip-anchor"><span class="swarm-unavailable-check ui-button" style="display:inline-flex;align-items:center;gap:4px;padding:0 6px;border:1px solid #444;white-space:nowrap"><i style="display:inline-block;width:10px;height:10px;background:#e8a33d"></i><span class="swarm-unavailable-check-text">Check now</span></span></span>`
            : "";
    return `<span class="swarm-unavailable-chip swarm-unavailable-chip--${kind}"><i class="fa-solid fa-circle-exclamation swarm-unavailable-icon" style="display:inline-block;width:10px;height:10px;background:#e8a33d"></i><span class="swarm-unavailable-label">${text}</span></span>${check}`;
}

/**
 * A row as `AgentCardHead` lays it out: the name and its chips in `.swarm-row-chips`, the rest after it.
 * `parked`: the "No pane" mark. `name`: the agent's name (a long one wraps sooner). `unavailable`: the
 * "agent can't run" chip that takes the status chip's place.
 */
function row(
    id: string,
    width: number,
    parked: boolean,
    quiet = false,
    state = "Waiting for an answer",
    name = "Quill",
    unavailable?: UnavailableKind,
    aims?: "healthy" | "slipped",
    chip: { mode: string; words: string } = { mode: "auto", words: "1 slipped" }
): string {
    const mark = parked
        ? `<span class="swarm-nopane-slot"><span class="ui-tag ui-tag--chip ui-tag--ok ui-tag--sm">No pane</span></span>`
        : "";
    const stateMarkup = unavailable
        ? unavailableState(unavailable)
        : `<span class="swarm-status-chip" style="display:inline-flex;align-items:center;gap:4px;padding:0 6px;border:1px solid #444;white-space:nowrap"><i style="display:inline-block;width:6px;height:6px;background:#58c142;border-radius:3px"></i><span class="swarm-status-label">${state}</span></span>`;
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
${stateMarkup}
${quiet ? `<span class="swarm-quiet">quiet 22 min</span>` : ""}
<span class="swarm-supervisor-chip${aims === "slipped" ? " swarm-supervisor-chip--slipped" : ""}"><i style="display:inline-block;width:14px;height:14px;background:#777"></i><span class="swarm-supervisor-mode">${chip.mode}</span>${aims ? `<span class="swarm-supervisor-aims">${chip.words}</span><span class="swarm-supervisor-aims-count">2</span>` : ""}</span>
</div></div></div>`;
}

// Every 20 px: where the chips wrap depends on the fonts, so the test sweeps instead of naming one width.
const WIDTHS = Array.from({ length: 21 }, (_, i) => 160 + i * 20);

// Where the "quiet 22 min" note sits beside the name: from the narrowest pane the layout allows up to a wide one.
const QUIET_WIDTHS = [196, 210, 220, 236, 250, 260, 270, 280, 300, 330, 360, 420];

// A long name at a few widths, so the chip line is narrow enough that the chips have to wrap.
const LONG_NAME_WIDTHS = [200, 240, 280, 320];

// Names longer than the room there is for them: the name gives its words up with an ellipsis, the chips stay whole,
// and nothing runs past the pane (the look check found this failing at 300 px with 26+ letter names).
const LONG_NAMES: Array<[string, string]> = [
    ["l21", "Quillmaster-the-third"],
    ["l32", "Quillmaster-the-third-of-its-name"],
];
const LONG_NAME_PANES = [240, 300, 440];

// The "agent can't run" chip is the widest state chip: at 320 px and below, the name's group gives way to its floor
// and the chip is cut with an ellipsis, never the name painting over it (#50065).
const UNAVAILABLE_WIDTHS = [160, 200, 220, 240, 260, 280, 300, 320, 340, 360, 400, 440, 560];

// A narrow pane shows the number of initiatives for their words; a wide one, the words.
const AIMS_WIDTHS = [200, 300, 440, 480, 520];
// The longest words the chip says of initiatives, beside a mode, at the widths where the name lost its room to them.
const AIMS_NAME_WIDTHS = [330, 340, 360, 380, 420, 460, 480, 500, 540];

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
  const grp = q('.swarm-row-chips');
  const gr = grp.getBoundingClientRect();
  const stateChip = q('.swarm-unavailable-chip') || q('.swarm-status-chip');
  const sr = stateChip ? stateChip.getBoundingClientRect() : null;
  const sup = q('.swarm-supervisor-chip');
  const supR = sup.getBoundingClientRect();
  const chipLabel = stateChip ? stateChip.querySelector('.swarm-unavailable-label') || stateChip.querySelector('.swarm-status-label') : null;
  const xOverlap = sr ? Math.min(nr.right, sr.right) - Math.max(nr.left, sr.left) : 0;
  const yOverlap = sr ? Math.min(nr.bottom, sr.bottom) - Math.max(nr.top, sr.top) : 0;
  const groupMin = parseFloat(getComputedStyle(grp).minWidth);
  result[tree.id] = {
    supervisor: supR.width >= 14 && supR.left >= rr.left - 0.5 && supR.right <= rr.right + 0.5 && supR.bottom <= rr.bottom + 0.5 && sup.scrollWidth <= sup.clientWidth + 1,
    row: { scrollWidth: r.scrollWidth, clientWidth: r.clientWidth, height: +rr.height.toFixed(1) },
    groupW: +gr.width.toFixed(1),
    groupMin: isNaN(groupMin) ? 0 : +groupMin.toFixed(1),
    labelW: +nr.width.toFixed(1),
    labelInGroup: nr.left >= gr.left - 0.5 && nr.right <= gr.right + 0.5 && nr.top >= gr.top - 0.5 && nr.bottom <= gr.bottom + 0.5,
    labelOverChip: !!sr && xOverlap > 0.5 && yOverlap > 0.5,
    chipLabelCut: !!chipLabel && chipLabel.scrollWidth > chipLabel.clientWidth + 0.5,
    name: fits(name, name) && name.scrollWidth <= name.clientWidth + 0.5,
    // A name with more words than room: drawn with an ellipsis (its scrollWidth is then wider than its box).
    nameCut: name.scrollWidth > name.clientWidth + 0.5,
    // The state word at the row's end, whole: a long name must not take the room it needs.
    status: (() => { const s = q('.swarm-status-chip'), l = q('.swarm-status-label'); return !!s && !!l && fits(l, s) && l.scrollWidth <= l.clientWidth + 0.5; })(),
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
    // The Supervisor button, whole enough to press and inside the row.
    supervisor: (() => { const c = q('.swarm-supervisor-chip').getBoundingClientRect(); return c.width >= 14 && c.height > 0 && c.left >= rr.left - 0.5 && c.right <= rr.right + 0.5; })(),
    mode: (() => { const m = q('.swarm-supervisor-mode'); return !!m && getComputedStyle(m).display !== 'none'; })(),
    // What says the initiatives are there, and in what colour: the words, or the number in their place.
    aims: (() => { const el = [q('.swarm-supervisor-aims'), q('.swarm-supervisor-aims-count')].find((x) => x && getComputedStyle(x).display !== 'none'); return el ? { text: el.textContent, color: getComputedStyle(el).color } : null; })(),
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
    supervisor: boolean;
    groupW: number;
    groupMin: number;
    labelW: number;
    labelInGroup: boolean;
    labelOverChip: boolean;
    chipLabelCut: boolean;
    name: boolean;
    nameCut: boolean;
    mode: boolean;
    status: boolean;
    model: boolean;
    modelWhole: boolean;
    wrapped: boolean;
    firstLine: number;
    seatTop: number | null;
    modelTop: number | null;
    badgeBox: { top: number; bottom: number; h: number; slotH: number } | null;
    lanH: number;
    seatVisible: boolean;
    supervisor: boolean;
    aims: { text: string; color: string } | null;
    note: boolean;
    mark: boolean;
    markVisibleWidth: number;
    markWidth: number;
    age: boolean;
    ctx: boolean;
}

let measured: Record<string, Measured> = {};

if (BROWSER) beforeAll(async () => {
    const html = [
        ...WIDTHS.flatMap((w) => [row(`plain-${w}`, w, false), row(`parked-${w}`, w, true)]),
        ...QUIET_WIDTHS.flatMap((w) => [row(`nonote-${w}`, w, false, false, "idle"), row(`note-${w}`, w, false, true, "idle")]),
        ...LONG_NAME_WIDTHS.flatMap((w) => [row(`long-${w}`, w, false, false, "idle", "Quillmaster-9")]),
        ...LONG_NAME_PANES.flatMap((w) => LONG_NAMES.map(([id, name]) => row(`${id}-${w}`, w, false, false, "idle", name))),
        // A short state word at the widths the look check compared against main: the row must stay one line there.
        ...[240, 300, 440].map((w) => row(`idle-${w}`, w, false, false, "idle")),
        // An agent that can't run: its chip is the widest state chip, and its name is longer than the floor it
        // gives way to (the name used in the look check's repro, #50065).
        ...UNAVAILABLE_WIDTHS.flatMap((w) => UNAVAILABLE_KINDS.map((kind) => row(`${kind}-${w}`, w, false, false, "idle", "Deephar", kind))),
        // A name longer than its floor with the widest chip: it ellipsizes at the floor, never over the chip.
        row("quota-long-320", 320, false, false, "idle", "Quillmaster-the-third-of-its-name", "quota"),
        ...AIMS_WIDTHS.flatMap((w) => (["healthy", "slipped"] as const).map((a) => row(`aims-${a}-${w}`, w, false, false, "idle", "Quill", undefined, a))),
        ...AIMS_NAME_WIDTHS.map((w) => row(`named-${w}`, w, false, false, "idle", "web-frontend", undefined, "healthy", { mode: "Steady", words: "2 initiatives" })),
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

    it("moves the chip group to a line of its own below 240 px, so nothing is cut to a stub", () => {
        // The follow-up from the Linux look check (#49711): at 190-230 px the row's fixed parts left the group
        // narrower than one chip, and the name, the seat chip and the model chip were cut. The group now takes
        // the row's own line at those widths, at its full width, and the row grows to it.
        for (const w of WIDTHS.filter((v) => v <= 240)) {
            const m = measured[`plain-${w}`];
            expect(m.groupW, `group not on its own line at ${w}px: ${JSON.stringify({ g: m.groupW, w })}`).toBeGreaterThanOrEqual(w - 40);
            expect(m.row.height, `row did not grow for the group's line at ${w}px`).toBeGreaterThan(36);
        }
        // Above it the group shares the row's line while it fits, and the row stays one line at a wide pane.
        for (const w of [440, 560]) {
            const m = measured[`plain-${w}`];
            expect(m.groupW, `group took its own line at ${w}px with room to share`).toBeLessThan(w - 60);
            expect(m.row.height, `row grew at ${w}px with room to share`).toBeCloseTo(36, 0);
        }
        // And nothing wider than the pane, wrapped or not.
        for (const w of WIDTHS) {
            for (const key of [`plain-${w}`, `parked-${w}`]) {
                expect(measured[key].row.scrollWidth, key).toBeLessThanOrEqual(measured[key].row.clientWidth + 1);
            }
        }
    });

    it("shows the Supervisor chip whole at every width, with and without the No pane mark", () => {
        for (const w of WIDTHS) {
            for (const key of [`plain-${w}`, `parked-${w}`]) {
                expect(measured[key].supervisor, `Supervisor chip missing or cut at ${key}`).toBe(true);
            }
        }
    });

    it("never cuts a chip to a stub in a plain row at any width, nor in a parked row outside 281-439 px", () => {
        // A plain row: whole chips everywhere, from 160 px to 560 px.
        for (const w of WIDTHS) {
            const m = measured[`plain-${w}`];
            expect(m.seatVisible, `seat cut at plain-${w}: ${JSON.stringify(m)}`).toBe(true);
            expect(m.modelWhole, `model cut at plain-${w}: ${JSON.stringify(m)}`).toBe(true);
        }
        // A parked row carries the "No pane" mark too: above the 280 px wrap and below the room a wide row has, the
        // mark plus a long state word can leave the group under one chip, and there the chip ellipsizes rather than
        // the row growing the mark onto a line of its own. Below 280 px the group has its own line, and from 440 px
        // there is room again.
        for (const w of [...WIDTHS.filter((v) => v <= 280 || v >= 440)]) {
            const m = measured[`parked-${w}`];
            expect(m.seatVisible, `seat cut at parked-${w}: ${JSON.stringify(m)}`).toBe(true);
            expect(m.modelWhole, `model cut at parked-${w}: ${JSON.stringify(m)}`).toBe(true);
        }
        for (const w of LONG_NAME_PANES) {
            for (const [id] of LONG_NAMES) {
                expect(measured[`${id}-${w}`].seatVisible, `seat cut for ${id} at ${w}px`).toBe(true);
                expect(measured[`${id}-${w}`].modelWhole, `model cut for ${id} at ${w}px`).toBe(true);
            }
        }
    });

    it("keeps a normal-width row on one line: the wrap applies below 280 px, not at 300 or 440", () => {
        // The macOS look check's item 3: a row with a short state word must still be 36 px at 300 and 440 px, as
        // before the narrow-width fix; only below 280 px does the row wrap the chip group onto its own line.
        for (const w of [300, 440]) {
            const m = measured[`idle-${w}`];
            expect(m.row.height, `row grew at ${w}px with a short state: ${JSON.stringify(m.row)}`).toBeCloseTo(36, 0);
            expect(m.groupW, `group took its own line at ${w}px`).toBeLessThan(w - 60);
            expect(m.status && m.seatVisible && m.modelWhole, `a part cut at ${w}px`).toBe(true);
        }
        expect(measured["idle-240"].row.height, "row did not wrap at 240px").toBeGreaterThan(36);
    });

    it("keeps even a 32-letter name whole where there is room, and ellipsizes it at 300 px as before", () => {
        // Below 280 px the group's own line holds it whole; at 300 px the group shares the row's line again and the
        // name ellipsizes, which is what main does at that width (the look check's comparison).
        expect(measured["l32-240"].name, "32-letter name cut at 240px").toBe(true);
        expect(measured["l32-300"].nameCut, "32-letter name not ellipsized at 300px").toBe(true);
        expect(measured["l32-300"].row.scrollWidth).toBeLessThanOrEqual(measured["l32-300"].row.clientWidth + 1);
        expect(measured["l32-440"].name, "32-letter name cut at 440px").toBe(true);
        for (const w of [240, 300, 440]) {
            expect(measured[`l32-${w}`].status, `state word cut at ${w}px`).toBe(true);
            expect(measured[`l32-${w}`].seatVisible && measured[`l32-${w}`].modelWhole, `a chip cut at ${w}px`).toBe(true);
        }
    });

    it("keeps the Supervisor button at every width, since it is the way to its menu and the initiatives", () => {
        for (const w of WIDTHS) {
            for (const key of [`plain-${w}`, `parked-${w}`]) {
                expect(measured[key].supervisor, `no Supervisor button at ${key}: ${JSON.stringify(measured[key])}`).toBe(true);
            }
        }
        for (const w of UNAVAILABLE_WIDTHS) {
            for (const kind of UNAVAILABLE_KINDS) {
                expect(measured[`${kind}-${w}`].supervisor, `no Supervisor button at ${kind}-${w}`).toBe(true);
            }
        }
    });

    it("colours a slipped initiative in a narrow pane too, where its number stands for the words", () => {
        for (const w of AIMS_WIDTHS) {
            const slipped = measured[`aims-slipped-${w}`].aims;
            const healthy = measured[`aims-healthy-${w}`].aims;
            expect(slipped?.text, `at ${w}`).toBe(w <= 480 ? "2" : "1 slipped");
            expect(slipped?.color, `at ${w}`).toBe("rgb(232, 163, 61)");
            expect(healthy?.color, `at ${w}`).not.toBe("rgb(232, 163, 61)");
        }
    });

    it("keeps the name whole and the row on one line beside an agent's initiatives", () => {
        const oneLine = measured["named-540"].row.height;
        for (const w of AIMS_NAME_WIDTHS) {
            const got = measured[`named-${w}`];
            expect({ name: got.name, height: got.row.height }, `at ${w}`).toEqual({ name: true, height: oneLine });
        }
    });

    it("gives up the chip's mode word below 395 px where it carries a count of initiatives", () => {
        expect([340, 380, 420].map((w) => measured[`named-${w}`].mode)).toEqual([false, false, true]);
        expect(measured["plain-380"].mode).toBe(true);
    });

    it("keeps the state word whole at every width we test", () => {
        for (const w of WIDTHS) {
            expect(measured[`plain-${w}`].status, `state word cut at ${w}px: ${JSON.stringify(measured[`plain-${w}`])}`).toBe(true);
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
            if (!m.seatVisible || !m.badgeBox) continue;
            expect(Math.abs(m.badgeBox.top), `band above the chip at ${w}px: ${JSON.stringify(m.badgeBox)}`).toBeLessThanOrEqual(1);
            expect(Math.abs(m.badgeBox.bottom), `band below the chip at ${w}px: ${JSON.stringify(m.badgeBox)}`).toBeLessThanOrEqual(1);
        }
    });

    it("draws the role chip the LAN chip's height, not stretched by its slot", () => {
        // A slot taller than the chip stretches the pill to the slot's height: the box (its wash and outline) is
        // then taller than the LAN chip beside it, which reads as padding above and below the words (Kanban #49548).
        for (const w of WIDTHS) {
            const m = measured[`parked-${w}`];
            if (!m.seatVisible || !m.badgeBox || !m.lanH) continue;
            expect(m.badgeBox.h, `role chip ${m.badgeBox.h}px beside the LAN chip's ${m.lanH}px at ${w}px`).toBeCloseTo(m.lanH, 1);
        }
    });

    it("keeps a short name whole at every width we test", () => {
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

    it("gives the name's chip group the name's floor and never paints the name over the cannot-run chip", () => {
        for (const w of UNAVAILABLE_WIDTHS) {
            for (const kind of UNAVAILABLE_KINDS) {
                const key = `${kind}-${w}`;
                const m = measured[key];
                expect(m.labelOverChip, `name paints over the state chip at ${key}: ${JSON.stringify(m)}`).toBe(false);
                expect(m.labelInGroup, `name paints outside its chip group at ${key}: ${JSON.stringify(m)}`).toBe(true);
                expect(m.row.scrollWidth, `row grows past the pane at ${key}: ${JSON.stringify(m.row)}`).toBeLessThanOrEqual(m.row.clientWidth + 1);
            }
        }
    });

    it("keeps the name at its floor (5ch under 280 px, 6ch above) instead of collapsing to 0-2 px", () => {
        for (const w of UNAVAILABLE_WIDTHS.filter((v) => v >= 220)) {
            for (const kind of UNAVAILABLE_KINDS) {
                const key = `${kind}-${w}`;
                const m = measured[key];
                expect(m.groupMin, `no chip-group floor at ${key}`).toBeGreaterThan(0);
                expect(m.labelW, `name collapsed at ${key}: ${JSON.stringify(m)}`).toBeGreaterThanOrEqual(m.groupMin - 0.5);
                expect(m.labelW, `name collapsed at ${key}: ${JSON.stringify(m)}`).toBeGreaterThan(20);
            }
        }
        // The widest chip gives up its words with an ellipsis before the name's floor does (320-360 px), and a wide
        // pane leaves the chip whole. Under 280 px the chip group has a line of its own, so the chip is whole there too.
        for (const w of [300, 320, 340, 360]) {
            const m = measured[`quota-${w}`];
            expect(m.chipLabelCut, `quota chip not cut at ${w}px: ${JSON.stringify(m)}`).toBe(true);
        }
        expect(measured["quota-560"].chipLabelCut, "quota chip cut at 560px").toBe(false);
        expect(measured["quota-240"].chipLabelCut, "quota chip cut at 240px with its own line").toBe(false);
    });

    it("ellipsizes a long name at its floor, never over the cannot-run chip", () => {
        const m = measured["quota-long-320"];
        expect(m.nameCut, `long name not ellipsized at 320px: ${JSON.stringify(m)}`).toBe(true);
        expect(m.labelOverChip, `long name paints over the chip: ${JSON.stringify(m)}`).toBe(false);
        expect(m.labelInGroup, `long name paints outside its chip group: ${JSON.stringify(m)}`).toBe(true);
        expect(m.row.scrollWidth, `row grows past the pane: ${JSON.stringify(m.row)}`).toBeLessThanOrEqual(m.row.clientWidth + 1);
    });
});
