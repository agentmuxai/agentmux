// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A Fleet row's head, measured in a real browser: the leading controls, then the icon, the name and every tag as one
 * line that wraps like text, with the status pinned at its top right
 * (docs/specs/SPEC_FLEET_ROW_ONE_WRAPPING_LINE_2026_12_27.md).
 *
 * This compiles the real `swarm-view.scss`, `swarm-seats.scss` and the Tag and Pill styles, lays a row out the way
 * `RowHead` does, and measures it at each width. It skips, rather than fails, on a machine with no usable browser
 * (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const UI = join(__dirname, "../../element/ui");
const css = [join(__dirname, "swarm-view.scss"), join(__dirname, "swarm-seats.scss"), join(__dirname, "swarm-tags.scss"), join(UI, "tag.scss"), join(UI, "pill.scss"), join(UI, "ui.scss")]
    .map((f) => sass.compile(f).css)
    .join("\n");

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#333;
--font-sans:Arial,sans-serif;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--leading-tight:1.2;
--space-1:2px;--space-1-5:3px;--space-2:4px;--radius-full:999px;--radius-sm:3px;--tint-3:#2a2a2a;--success-color:#58c142;
--success-edge:#3a7a2c;--highlight-bg-color:#333;--model-sonnet:#497bf8;--model-sonnet-edge:#9ab4fb;
--warning-text-color:#e8a33d;--warning-color:#e8a33d}
*{box-sizing:border-box}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}
.pane{margin:6px 0}`;

const box = (w: number, h = w) => `<i style="display:inline-block;flex:none;width:${w}px;height:${h}px;background:#888"></i>`;
const tag = (text: string, cls = "", tone = "neutral") => `<span class="ui-tag ui-tag--chip ui-tag--${tone} ui-tag--sm ${cls}">${text}</span>`;
const seat = `<span class="swarm-seat-slot">${tag("Worker", "swarm-seat-badge ui-tag--xs").replace(" ui-tag--sm", "")}</span>`;
const model = `<span class="ui-tag-anchor">${tag("Sonnet 5.5", "swarm-model-tag")}</span>`;

/** Every mark a local agent's row can carry after its model, in the row's order. */
const EVERY_MARK = [
    tag("Steady · 3/15 · 2 initiatives", "swarm-supervisor-words"),
    tag("No pane", "", "ok"),
    `<span data-testid="swarm-gate-chip">${tag("MuxAPI only")}</span>`,
    tag("Privacy: limited"),
    `<span class="block-frame-unseen-turns" style="width:6px;height:6px"></span>`,
    `<span class="messages-unread-chip"><span class="ui-pill ui-pill--accent">${box(10)}12</span></span>`,
    `<span class="swarm-reg-badge">${box(10)}<span class="swarm-reg-badge-label">Also claimed elsewhere</span></span>`,
    `<span class="swarm-held">2 held</span>`,
    `<span class="swarm-mcp-health">Tools down</span>`,
    `<span class="swarm-build-slot">Building 4 min</span>`,
    `<button class="spend-chip-button" style="display:inline-flex;padding:0;border:0;background:none">${tag("$4.20 of $50 today")}</button>`,
    `<span class="swarm-long-tool">Running cargo build --release · 12 min</span>`,
    `<span class="swarm-quiet">quiet 22 min</span>`,
    `<span class="swarm-ctx-size">64k context</span>`,
    `<span class="swarm-agent-collapsed-count">4 hidden</span>`,
].join("");

// A stopped agent's status is itself a tag (AgentRuntimeChip), so it has to sit like the tags beside it.
const stoppedPill = `<span class="ui-pill ui-pill--neutral agent-runtime-chip">${box(10)}Stopped</span>`;

type State = "idle" | "question" | "quota" | "signed_out" | "paused";

/** A state's chip as swarm-status-chip.tsx builds it, and the age the card puts after it. */
function chip(word: string, age = "", countdown = ""): string {
    const mark = word === "working" || word === "question" ? `<span class="swarm-status-spinner">|</span>` : `<span class="swarm-status-dot"></span>`;
    const after = countdown ? `<span class="swarm-status-countdown">${countdown}</span>` : "";
    return `<span class="swarm-status-chip"><span class="swarm-status-word">${mark}<span class="swarm-status-label">${word}</span></span>${after}</span>${age ? `<span class="swarm-row-age">${age}</span>` : ""}`;
}

function status(state: State): string {
    if (state === "quota" || state === "signed_out") {
        const words = state === "quota" ? "Out of quota · until Sun 7 PM" : "Signed out";
        const check =
            state === "quota"
                ? `<span class="ui-tooltip-anchor"><button class="swarm-unavailable-check" style="display:inline-flex;gap:4px;padding:0 6px;white-space:nowrap">${box(10)}<span class="swarm-unavailable-check-text">Check now</span></button></span>`
                : "";
        return `<span class="swarm-unavailable-chip">${box(10)}<span class="swarm-unavailable-label">${words}</span></span>${check}`;
    }
    // A question's chip carries its countdown, or "paused", after the word.
    if (state === "paused") return chip("question", "", "· paused");
    return chip(state, state === "idle" ? "11h" : "");
}

interface Row {
    name?: string;
    marks?: string;
    state?: State;
    /** Another computer's "Out of quota" or "Signed out", which swarm-view.tsx wraps for its tooltip. */
    remote?: string;
    /** A stopped agent: no checkbox or Supervisor, and Start and Open. */
    stopped?: boolean;
    /** The status box's own markup, instead of `state`'s. */
    chip?: string;
    /** Another computer's agent that can be opened: its name is `RemoteOpenName`'s control. */
    opens?: boolean;
    spinning?: boolean;
}

/** As `RemoteOpenName` draws it (swarm-remote-open-ui.tsx); `spinning` while a slow open runs. */
const openName = (name: string, spinning = false) =>
    `<span role="button" tabindex="0" class="ui-button ui-tone-quiet ui-button--link ui-button--opens swarm-remote-agent-open${spinning ? " ui-button--spin-over" : ""}">${spinning ? `<span class="ui-button-spinner">${box(10)}</span>` : ""}${name}</span>`;

/** A row as `RowHead` lays it out. */
function row(id: string, width: number, { name = "Quill", marks = "", state = "idle", remote, stopped = false, chip: own, opens = false, spinning = false }: Row = {}, zoom = 1): string {
    const remoteStatus = remote ? `<span class="swarm-remote-agent-status"><span class="swarm-unavailable-chip">${box(10)}<span class="swarm-unavailable-label">${remote}</span></span></span>` : "";
    const button = (label: string) => `<button style="padding:0 8px;height:20px;white-space:nowrap">${label}</button>`;
    return `<div class="pane" style="width:${width}px;zoom:${zoom}"><div class="swarm-tree" id="${id}"><div class="${stopped ? "swarm-stopped" : "swarm-agent-group"}"><div class="${stopped ? "swarm-stopped__row" : ""}"><div class="swarm-agent-row">
<span class="swarm-row-lead"><span class="swarm-row-lead__select">${stopped ? "" : box(18)}</span><span class="swarm-row-lead__supervisor">${stopped ? "" : `<button class="swarm-supervisor-chip" style="height:20px">${box(12)}</button>`}</span><span class="swarm-row-lead__chevron"></span></span>
<div class="swarm-row-line"><span class="swarm-row-status">${stopped ? stoppedPill : remoteStatus || own || status(state)}</span><span class="swarm-row-identity"><span class="swarm-agent-icon">${box(16)}</span><span class="swarm-agent-label">${opens ? openName(name, spinning) : name}</span></span><span class="swarm-row-marks">${seat}${model}${marks}</span></div>
${stopped ? `<span class="swarm-row-actions">${button("Start")}${button("Open")}</span>` : ""}
</div><div class="swarm-activity-summary">Adding tests</div></div></div></div></div>`;
}

// What the list of a 128 px pane, and of panes a little wider, is left with: 119 px at 100% zoom and 56 at 200%.
const NARROW = [56, 64, 80, 100, 101, 119, 140, 160];
// Pane widths, before the pane's own 200% zoom halves them.
const ZOOMED = [128, 280, 300, 520];
const LONG_NAME = "Quillmaster-the-third-of-its-name";
// From the narrowest a pane goes (128 px) up.
const WIDTHS = [128, 160, 200, 240, 260, 280, 281, 300, 320, 360, 400, 440, 480, 520, 560, 700, 900];
const STATES: readonly State[] = ["idle", "question", "quota", "signed_out", "paused"];
const SETS: Array<[string, Row]> = [
    ["plain", {}],
    ["every", { marks: EVERY_MARK }],
    ["long", { name: LONG_NAME, marks: EVERY_MARK }],
    ["stopped", { name: "web-frontend", stopped: true }],
    ["remote-quota", { name: "Deephar", remote: "Out of quota" }],
    ["remote-signed-out", { name: "Deephar", remote: "Signed out" }],
    ...STATES.map((state): [string, Row] => [state, { name: "Deephar", state }]),
];

const CHIPS: Array<[string, string]> = [
    ...["idle", "stopped", "working", "question", "error"].flatMap((word) => ["just now", "11h", "23s"].map((age): [string, string] => [`${word} ${age}`, chip(word, age)])),
    ["question, counting down", chip("question", "", "23s")],
    ["question, paused", chip("question", "", "· paused")],
    // Another computer's row wraps its chip for the tooltip, and has no age.
    ...["idle", "working", "question"].map((word): [string, string] => [`${word}, on another computer`, `<span class="swarm-remote-agent-status">${chip(word)}</span>`]),
    // The states with no chip of their own, here and on another computer.
    ...(["signed_out", "quota"] as const).flatMap((state): Array<[string, string]> => [
        [state, status(state)],
        [`${state}, on another computer`, `<span class="swarm-remote-agent-status">${status(state)}</span>`],
    ]),
];
// The app's skins set sans and monospace faces, whose widths differ.
const FONTS = ["Arial, sans-serif", "Menlo, monospace"];
// The list widths of a 128 px pane (119) and a little narrower, then pane widths one step apart where rows change shape.
const CHIP_WIDTHS = [56, 80, 100, 101, 104, 112, 119, ...Array.from({ length: 29 }, (_, i) => 128 + i * 4), 280, 281, 320, 440, 700];
const chipRows = FONTS.flatMap((font, f) => CHIPS.flatMap(([, markup], c) => CHIP_WIDTHS.map((w) => `<div style="font-family:${font}">${row(`chip-${f}-${c}-${w}`, w, { name: "Wellington", chip: markup })}</div>`)));
/** Every chip row from `from` px up: by default the narrowest a 100% zoom pane leaves. */
const chips = (check: (m: Measured, where: string) => void, from = 101) => {
    FONTS.forEach((font, f) => CHIPS.forEach(([name], c) => CHIP_WIDTHS.filter((w) => w >= from).forEach((w) => check(measured[`chip-${f}-${c}-${w}`], `${name} at ${w}px, ${font}`))));
};

// Another computer's long name, at the widths where the line still flows round the status (above 280 px).
const FAR_NAME = "Rowan-Kensington-Assistant";
const FAR_WIDTHS = [281, 290, 300, 310, 320, 330, 340, 350, 360, 370, 380, 390, 400];
const FAR_STATES: readonly State[] = ["idle", "question", "signed_out", "quota"];
const farRows = FONTS.flatMap((font, f) => FAR_STATES.flatMap((state) => FAR_WIDTHS.flatMap((w) => [false, true].map((opens) => {
    const remote = `<span class="swarm-remote-agent-status">${status(state)}</span>`;
    return `<div style="font-family:${font}">${row(`far-${f}-${state}-${w}-${opens}`, w, { name: FAR_NAME, chip: remote, opens })}</div>`;
}))));

const spinRows = FONTS.flatMap((font, f) => FAR_WIDTHS.flatMap((w) => [false, true].map((spinning) =>
    `<div style="font-family:${font}">${row(`spin-${f}-${w}-${spinning}`, w, { name: FAR_NAME, opens: true, spinning })}</div>`)));

const MEASURE = `
// Tags that share a line must share its top and bottom.
const unevenTags = (line) => {
  const tags = [...line.querySelectorAll('.ui-tag, .ui-pill, .swarm-agent-collapsed-count')].map((el) => ({ words: el.textContent, box: el.getBoundingClientRect() })).sort((a, b) => a.box.top - b.box.top);
  const rows = [];
  for (const t of tags) {
    const row = rows.find((r) => Math.abs((r[0].box.top + r[0].box.bottom) - (t.box.top + t.box.bottom)) < r[0].box.height);
    if (row) row.push(t); else rows.push([t]);
  }
  return rows.flatMap((r) => r.filter((t) => Math.abs(t.box.top - r[0].box.top) > 0.5 || Math.abs(t.box.bottom - r[0].box.bottom) > 0.5)
    .map((t) => t.words + ' ' + t.box.top.toFixed(1) + '-' + t.box.bottom.toFixed(1) + ' beside ' + r[0].words + ' ' + r[0].box.top.toFixed(1) + '-' + r[0].box.bottom.toFixed(1)));
};
const result = {};
for (const tree of document.querySelectorAll('.swarm-tree')) {
  const r = tree.querySelector('.swarm-agent-row');
  const q = (s) => r.querySelector(s);
  const R = (el) => el.getBoundingClientRect();
  const rr = R(r);
  const shown = (el) => getComputedStyle(el).display !== 'none' && R(el).width > 0;
  const whole = (el) => el.scrollWidth <= el.clientWidth + 0.5;
  const line = q('.swarm-row-line');
  const name = q('.swarm-agent-label');
  const statusBox = q('.swarm-row-status');
  const items = [...line.querySelectorAll(':scope > :not(.swarm-row-marks, .swarm-row-identity), :scope > .swarm-row-identity > *, :scope > .swarm-row-marks > *')].filter((c) => c !== statusBox && shown(c));
  const icon = q('.swarm-agent-icon');
  const nameRects = [...name.getClientRects()];
  const overlaps = (a, b) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0.5 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0.5;
  // Items that start a wrapped line: the leftmost of each line below the first.
  const firstTop = R(icon).top;
  const wrappedLefts = items.filter((el) => R(el).top > firstTop + 18).map((el) => R(el).left);
  const actions = q('.swarm-row-actions');
  const status = q('.swarm-status-label');
  // Not what an ellipsis already hides.
  const inSight = [...r.querySelectorAll('*')].filter((el) => {
    for (let p = el.parentElement; p && p !== r; p = p.parentElement) if (getComputedStyle(p).overflowX !== 'visible') return false;
    return shown(el);
  });
  const mid = (el) => (R(el).top + R(el).bottom) / 2;
  const mark = q('.swarm-status-dot, .swarm-status-spinner');
  const said = [mark, status, q('.swarm-status-countdown'), q('.swarm-row-age')].filter((el) => el && shown(el));
  const controls = [q('.swarm-row-lead__select > *'), q('.swarm-supervisor-chip'), q('.swarm-agent-icon > *'), q('.swarm-model-tag')].filter(Boolean).map(R);
  const statusLines = [];
  for (const el of said) if (!statusLines.some((t) => Math.abs(t - mid(el)) < 7)) statusLines.push(mid(el));
  // What the status says on one line, with its gaps, and the room it has: the row's whole line, or from 160 to 280 px
  // what the leading controls (and their 47 px) leave of it.
  const treeWidth = tree.clientWidth;
  const room = line.getBoundingClientRect().width - (treeWidth >= 160 && treeWidth <= 280 && !tree.querySelector('.swarm-stopped') ? 47 : 0);
  const oneLine = said.reduce((sum, el) => sum + R(el).width, 0) + 4 * Math.max(0, said.length - 1) + 2;
  result[tree.id] = {
    // Where the name starts, against its icon: 0 on the same line.
    nameStart: +(nameRects[0].top - R(icon).top).toFixed(1),
    nameRows: new Set([...nameRects].map((x) => Math.round(x.top))).size,
    nameBoxes: [...nameRects].map((x) => [x.left - rr.left, x.top - rr.top, x.width, x.height].map(Math.round).join(' ')).join(', '),
    // A spinning name's spinner: within the name's first line across, and centred on it.
    spinnerIn: q('.ui-button-spinner > i') ? ((s) => s.left >= nameRects[0].left - 0.5 && s.right <= nameRects[0].right + 0.5 && Math.abs((s.top + s.bottom) - (nameRects[0].top + nameRects[0].bottom)) <= 3)(R(q('.ui-button-spinner > i'))) : null,
    // The name below its icon although the line could hold the two side by side.
    iconApart: nameRects[0].top - R(icon).top >= 8 && R(icon).width + 5 + nameRects[0].width + 5 <= line.getBoundingClientRect().width,
    markApart: !!mark && !!status && Math.abs(mid(mark) - mid(status)) >= 7,
    covers: said.some((el) => [...controls, ...nameRects].some((o) => overlaps(R(el), o))),
    wrapsWithRoom: statusLines.length > 1 && oneLine <= room,
    height: +rr.height.toFixed(1),
    past: +Math.max(0, ...[...r.querySelectorAll('*')].filter(shown).map((el) => R(el).right - rr.right)).toFixed(1),
    scroll: r.scrollWidth - r.clientWidth,
    pastLeft: +Math.max(0, ...inSight.map((el) => rr.left - R(el).left)).toFixed(1),
    pastRight: +Math.max(0, ...inSight.map((el) => R(el).right - rr.right)).toFixed(1),
    pastBottom: +Math.max(0, ...inSight.map((el) => R(el).bottom - rr.bottom)).toFixed(1),
    iconTop: +(R(icon).top - R(line).top).toFixed(1),
    firstTop: +(Math.min(R(icon).top, R(statusBox).top) - R(line).top).toFixed(1),
    nameCut: name.scrollWidth > name.clientWidth + 0.5 && getComputedStyle(name).display !== 'inline',
    nameLines: new Set(nameRects.map((x) => Math.round(x.top))).size,
    nameOverStatus: nameRects.some((a) => overlaps(a, R(statusBox))),
    statusRight: +(rr.right - R(statusBox).right).toFixed(1),
    statusTop: +(R(statusBox).top - rr.top).toFixed(1),
    statusWhole: !status || (whole(status) && R(status).right <= rr.right + 0.5),
    statusSpill: +Math.max(0, ...inSight.filter((el) => statusBox.contains(el) && el !== statusBox).map((el) => R(statusBox).left - R(el).left)).toFixed(1),
    dotLeft: q('.swarm-status-chip') ? +(R(q('.swarm-status-chip').firstElementChild).left - R(statusBox).left).toFixed(1) : 0,
    supervisor: q('.swarm-supervisor-chip') ? R(q('.swarm-supervisor-chip')).width >= 14 && R(q('.swarm-supervisor-chip')).right <= rr.right + 0.5 : null,
    cutTags: [...line.querySelectorAll('.ui-tag')].filter((el) => !whole(el)).map((el) => el.textContent),
    uneven: unevenTags(line),
    iconLeft: +(R(icon).left - rr.left).toFixed(1),
    wrappedLeft: wrappedLefts.length ? +(Math.min(...wrappedLefts) - rr.left).toFixed(1) : null,
    summaryLeft: parseFloat(getComputedStyle(tree.querySelector('.swarm-activity-summary')).paddingLeft),
    actions: actions ? { tops: new Set([...actions.children].map((b) => Math.round(R(b).top))).size, ownLine: R(actions).top >= R(line).bottom - 1, past: +(R(actions).right - rr.right).toFixed(1) } : null,
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    markApart: boolean;
    iconApart: boolean;
    nameStart: number;
    nameRows: number;
    nameBoxes: string;
    spinnerIn: boolean | null;
    covers: boolean;
    wrapsWithRoom: boolean;
    height: number;
    past: number;
    scroll: number;
    pastLeft: number;
    pastRight: number;
    pastBottom: number;
    iconTop: number;
    firstTop: number;
    nameCut: boolean;
    nameLines: number;
    nameOverStatus: boolean;
    statusRight: number;
    statusTop: number;
    statusWhole: boolean;
    statusSpill: number;
    dotLeft: number;
    supervisor: boolean | null;
    cutTags: string[];
    uneven: string[];
    iconLeft: number;
    wrappedLeft: number | null;
    actions: { tops: number; ownLine: boolean; past: number } | null;
    summaryLeft: number;
}

let measured: Record<string, Measured> = {};
const each = (check: (m: Measured, set: string, width: number) => void) => {
    for (const [set] of SETS) for (const width of WIDTHS) check(measured[`${set}-${width}`], set, width);
};

if (BROWSER) beforeAll(async () => {
    const html = [
        ...SETS.flatMap(([set, options]) => WIDTHS.map((w) => row(`${set}-${w}`, w, options))),
        ...ZOOMED.map((w) => row(`zoomed-${w}`, w, { marks: EVERY_MARK }, 2)),
        ...SETS.flatMap(([set, options]) => NARROW.map((w) => row(`narrow-${set}-${w}`, w, options))),
        ...chipRows,
        ...farRows,
        ...spinRows,
    ].join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${html}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 1000, height: 4000 }
    );
    if (process.env.SWARM_DEBUG) console.log("MEASURED " + JSON.stringify(measured));
}, 90_000);

describe.skipIf(!BROWSER)("A Fleet row's head", () => {
    it("never runs past the pane, whatever it carries", () => {
        each((m, set, w) => expect([m.past <= 0.5, m.scroll <= 1], `${set} at ${w}px: ${JSON.stringify(m)}`).toEqual([true, true]));
    });

    it("keeps one line of 36 px while everything fits beside the status", () => {
        for (const w of [440, 560, 900]) expect(measured[`plain-${w}`].height, `at ${w}px`).toBeCloseTo(36, 0);
    });

    it("grows by wrapping, so no tag is cut where a line can hold it", () => {
        each((m, set, w) => {
            if (w >= 281) expect(m.cutTags, `${set} at ${w}px`).toEqual([]);
        });
        expect(measured["every-300"].height).toBeGreaterThan(measured["every-900"].height);
    });

    it("never cuts a name, and breaks one only where it is longer than a line", () => {
        each((m, set, w) => {
            expect([m.nameCut, m.nameOverStatus], `${set} at ${w}px`).toEqual([false, false]);
            if (set === "plain" || set === "every") expect(m.nameLines, `${set} at ${w}px`).toBe(1);
        });
        // Below 280 px a long name moves under the status whole before it breaks.
        expect(measured["long-280"].nameLines).toBe(1);
    });

    it("pins the status at the top right, its word whole", () => {
        each((m, set, w) => {
            expect(m.statusWhole, `${set} at ${w}px`).toBe(true);
            // A stopped agent's buttons come after its state, at the row's end.
            if (set !== "stopped") expect(Math.abs(m.statusRight - 6), `${set} at ${w}px`).toBeLessThanOrEqual(1);
            // At the narrowest a pane goes, a long state may start under the leading controls.
            if (w >= 160) expect(m.statusTop, `${set} at ${w}px`).toBeLessThanOrEqual(9);
        });
    });

    it("cuts a long state inside its own box, a local one's or another computer's, so it never lies over the name", () => {
        // A working or waiting word is never cut, so only the states that are.
        for (const set of ["quota", "signed_out", "paused", "remote-quota", "remote-signed-out"]) {
            for (const w of WIDTHS) expect(measured[`${set}-${w}`].statusSpill, `${set} at ${w}px`).toBeLessThanOrEqual(0.5);
            for (const w of NARROW) expect(measured[`narrow-${set}-${w}`].statusSpill, `${set} at ${w}px`).toBeLessThanOrEqual(0.5);
        }
    });

    it("keeps the Supervisor button at every width, since it is the way to its menu and the initiatives", () => {
        each((m, set, w) => {
            if (set !== "stopped") expect(m.supervisor, `${set} at ${w}px`).toBe(true);
        });
    });

    it("starts wrapped lines under the icon, and at 280 px and below at the row's left margin", () => {
        for (const set of ["every", "long"]) {
            for (const w of WIDTHS) {
                const m = measured[`${set}-${w}`];
                if (m.wrappedLeft === null) continue;
                expect(m.wrappedLeft, `${set} at ${w}px`).toBeCloseTo(w > 280 ? m.iconLeft : 14, 0);
            }
        }
        expect(measured["every-281"].iconLeft).toBeCloseTo(66, 0);
    });

    it("starts the lines under the head on the same edge as its wrapped tags", () => {
        each((m, set, w) => expect(m.summaryLeft, `${set} at ${w}px`).toBe(w > 280 ? 66 : 14));
    });

    it("gives the tags on one line the same top and bottom, whatever their size or wrapper, zoomed or not", () => {
        each((m, set, w) => expect(m.uneven, `${set} at ${w}px`).toEqual([]));
        for (const w of ZOOMED) expect(measured[`zoomed-${w}`].uneven, `at ${w}px, 200%`).toEqual([]);
    });

    it("keeps a stopped agent's Start and Open together, on a line of their own in a thin pane", () => {
        for (const w of WIDTHS) {
            const a = measured[`stopped-${w}`].actions!;
            expect([a.tops, a.past <= 0.5], `at ${w}px`).toEqual([1, true]);
            if (w <= 280) expect(a.ownLine, `at ${w}px`).toBe(true);
        }
        expect(measured["stopped-520"].actions!.ownLine).toBe(false);
    });

    it("keeps everything inside the row in the narrowest panes, on the left and below as much as on the right", () => {
        for (const [set] of SETS) {
            for (const w of NARROW) {
                const m = measured[`narrow-${set}-${w}`];
                expect([m.pastLeft <= 0.5, m.pastRight <= 0.5, m.pastBottom <= 0.5], `${set} at ${w}px: ${JSON.stringify(m)}`).toEqual([true, true, true]);
            }
        }
        for (const set of ["idle", "question"]) {
            for (const w of NARROW) expect(measured[`narrow-${set}-${w}`].statusWhole, `${set} at ${w}px`).toBe(true);
        }
    });

    it("keeps the state's dot at the left of its word where the status has a line of its own", () => {
        for (const set of ["idle", "question", "paused"]) {
            for (const w of NARROW.filter((w) => w <= 100)) expect(measured[`narrow-${set}-${w}`].dotLeft, `${set} at ${w}px`).toBeLessThanOrEqual(0.5);
        }
    });

    it("keeps the dot or spinner on the state word's line from a 128 px pane up, whatever follows the word", () => {
        chips((m, where) => expect(m.markApart, where).toBe(false));
    });

    it("lays no part of a state or its age over the controls, the icon, the name or a tag", () => {
        chips((m, where) => expect([m.covers, m.past <= 0.5, m.statusSpill <= 0.5], `${where}: ${JSON.stringify(m)}`).toEqual([false, true, true]), 0);
    });

    it("moves an age or a countdown off the state's line only where there is no room for both", () => {
        chips((m, where) => expect(m.wrapsWithRoom, where).toBe(false));
    });

    it("keeps a state at the row's top right from 160 px up, whatever follows its word", () => {
        chips((m, where) => {
            if (Number(/at (\d+)px/.exec(where)![1]) >= 160) expect(m.statusTop, where).toBeLessThanOrEqual(9);
        });
    });

    it("keeps the icon and the name on one line in a narrow pane, whatever the status leaves beside the controls", () => {
        // Above 280 px the line wraps as it did.
        chips((m, where) => {
            if (Number(/at (\d+)px/.exec(where)![1]) <= 280) expect(m.iconApart, where).toBe(false);
        }, 0);
        for (const [set] of SETS) {
            for (const w of WIDTHS.filter((w) => w <= 280)) expect(measured[`${set}-${w}`].iconApart, `${set} at ${w}px`).toBe(false);
            for (const w of NARROW) expect(measured[`narrow-${set}-${w}`].iconApart, `${set} at ${w}px`).toBe(false);
        }
    });

    it("wraps another computer's openable name like a local one, never leaving its icon on a line without it", () => {
        FONTS.forEach((font, f) => FAR_STATES.forEach((state) => FAR_WIDTHS.forEach((w) => {
            const local = measured[`far-${f}-${state}-${w}-false`];
            const far = measured[`far-${f}-${state}-${w}-true`];
            expect([far.nameStart < 8, far.nameRows, far.past <= 0.5], `${state} at ${w}px, ${font}`).toEqual([local.nameStart < 8, local.nameRows, true]);
        })));
    });

    it("shows a slow open's spinner where that name starts, the name's own room unchanged", () => {
        FONTS.forEach((font, f) => FAR_WIDTHS.forEach((w) => {
            const still = measured[`spin-${f}-${w}-false`];
            const spinning = measured[`spin-${f}-${w}-true`];
            expect([spinning.nameBoxes, spinning.spinnerIn], `at ${w}px, ${font}`).toEqual([still.nameBoxes, true]);
        }));
    });

    it("leaves no empty line at the top of a stopped agent's row", () => {
        // Its state, or its icon and name, start it.
        for (const w of [101, 119, 140, 160]) expect(measured[`narrow-stopped-${w}`].firstTop, `at ${w}px`).toBeLessThanOrEqual(2);
    });

    it("keeps the lines under the head on the tags' edge in the narrowest panes", () => {
        for (const w of NARROW) expect(measured[`narrow-plain-${w}`].summaryLeft, `at ${w}px`).toBe(w > 100 ? 14 : 4);
    });
});
