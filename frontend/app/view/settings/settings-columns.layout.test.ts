// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A Settings section that flows into columns, measured in a real browser (jsdom has no layout): the number of columns
 * for a pane's width at Settings zoom 100% and 150%, no row split across columns, a group header never alone at the
 * foot of a column, a single section staying one capped column, and the rules that ask a row (widget colors) firing for
 * a narrow column. Skips with no usable browser.
 * docs/specs/SPEC_SETTINGS_WIDE_PANE_COLUMNS_2026_11_20.md 3.2, 3.3, 3.5 and 5.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const ui = sass.compile(join(__dirname, "../../element/ui/ui.scss")).css;
const settings = sass.compile(join(__dirname, "settings.scss")).css;
const TOKENS = `:root{--text-xs:11px;--text-sm:12px;--space-0-5:2px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;
--space-4:16px;--space-6:24px;--success-text-color:#2e7d32;--main-text-color:#111;--secondary-text-color:#555;
--border-color:#ccc;--duration-linger:1500ms;--ease-standard:ease;--font-weight-medium:500}body{margin:0;font:13px sans-serif}`;

const field = (label: string, description: string, control: string, cls = "setting-row") =>
    `<div class="${cls}"><div class="ui-field ui-field--inline"><div class="ui-field-text">` +
    `<div class="ui-field-label-row"><label class="ui-field-label">${label}</label></div>` +
    `<div class="ui-field-description">${description}</div></div><div class="ui-field-control">${control}</div></div></div>`;
const TOGGLE = `<button class="ui-switch" role="switch" aria-checked="false"><span class="ui-switch-thumb"></span></button>`;
const SELECT = `<select class="ui-input setting-select"><option>Default</option></select>`;
const TEXT = `<input class="ui-input setting-text" type="text" value="">`;
const NUMBER = `<input class="ui-input setting-number" type="number" value="2000">`;
// Two fields can share the wide class: a text one (a region, a limit typed as "auto") takes the line when narrow, a
// number one (a daily cap, a timeout) is still small and keeps the label's line.
const WIDE_NUMBER = `<input class="ui-input setting-number setting-number--wide" type="number" value="30">`;
const WIDE_TEXT = `<input class="ui-input setting-number setting-number--wide" type="text" value="us-east-1">`;
const SWATCHES =
    `<div class="setting-widget-color"><span>Chip</span><div class="palette-swatches">${"<i></i>".repeat(15)}</div>` +
    `<button class="ui-button">Reset</button></div>`;

/** A row as Settings builds it: a compact Field, with the (i) inside the heading, joined to the label's last word. */
const compactField = (label: string, control: string, description = "Words that explain it") => {
    const m = /\S+$/.exec(label);
    const head = m ? label.slice(0, m.index) : "";
    const tail = m ? m[0] : label;
    return (
        `<div class="setting-row"><div class="ui-field ui-field--compact"><div class="ui-field-compact-anchor">` +
        `<div class="ui-field-compact-row"><div class="ui-field-heading"><label class="ui-field-label">${head}` +
        `<span class="ui-field-label-tail">${tail}<button class="ui-field-info" aria-hidden="true" tabindex="-1"></button></span></label></div>` +
        `<div class="ui-field-control">${control}</div></div></div>` +
        `<div class="ui-field-description ui-field-description--sr">${description}</div></div></div>`
    );
};

/** A section of 6 groups: a header, then 3 to 5 rows, so a column could end on a header if nothing kept it with its row. */
function flowSection(rows = 24): string {
    let html = "";
    let n = 0;
    for (let g = 0; n < rows; g++) {
        html += `<div class="settings-subheader" data-kind="header">Group ${g}</div>`;
        for (let i = 0; i < 3 + (g % 3) && n < rows; i++, n++) {
            const description = "Words that explain what this setting does, long enough to take two lines in a narrow column. ".repeat(1 + (n % 2));
            html += field(`Setting ${n}`, description, n % 3 === 0 ? SELECT : n % 3 === 1 ? TEXT : TOGGLE);
        }
    }
    return html;
}

/** One pane: the container the section is queried against, at `width` screen px under Settings zoom `zoom`. */
function pane(name: string, width: number, zoom: number, body: string, bodyClass = "settings-section-body", paneClass = ""): string {
    return (
        `<div class="settings-view-container ${paneClass}" data-case="${name}" style="width:${width / zoom}px;height:auto;zoom:${zoom};` +
        `overflow:hidden;margin-bottom:8px"><div class="settings-body"><div class="settings-scroll">` +
        `<div class="${bodyClass}">${body}</div></div></div></div>`
    );
}

// A classic scrollbar takes 15px from the scroller's width, as on Windows and Linux. The harness browser hides scrollbars
// (layout-browser.ts passes --hide-scrollbars), so a styled one takes no room here: the room is taken with padding, which
// narrows what the section and its rows have in just the same way.
const SCROLLBAR = `.classic-scrollbar .settings-scroll{box-sizing:border-box;padding-right:15px}`;

const MEASURE = `
const out = {};
for (const pane of document.querySelectorAll("[data-case]")) {
    const body = pane.querySelector(".settings-section-body");
    const items = [...body.children];
    const xs = new Set(items.map((el) => Math.round(el.getBoundingClientRect().left)));
    const rows = items.filter((el) => el.classList.contains("setting-row"));
    const headers = items.filter((el) => el.classList.contains("settings-subheader"));
    const colWidth = Math.max(...items.map((el) => el.getBoundingClientRect().width));
    const split = items.filter((el) => el.getClientRects().length > 1).length;
    // A header is alone at a column's foot when what follows it starts in another column.
    const aloneHeaders = headers.filter((h) => {
        const next = h.nextElementSibling;
        return next ? Math.abs(next.getBoundingClientRect().left - h.getBoundingClientRect().left) > 1 : false;
    }).length;
    // Each column's first item sits level with the first column's (a header's space above is a margin a break truncates).
    const firstTops = [...xs].map((x) => Math.min(...items.filter((el) => Math.round(el.getBoundingClientRect().left) === x).map((el) => el.getBoundingClientRect().top)));
    const topSpread = Math.max(...firstTops) - Math.min(...firstTops);
    // A group's last row alone at the top of a column: first in its column, after a row (so not its header's neighbour),
    // before a header or the end, in a group of two or more.
    const loneLast = items.filter((el, i) => {
        if (!el.classList.contains("setting-row") || i === 0) return false;
        const prev = items[i - 1], next = items[i + 1];
        if (!prev.classList.contains("setting-row")) return false;
        if (next && !next.classList.contains("settings-subheader")) return false;
        return Math.abs(el.getBoundingClientRect().left - prev.getBoundingClientRect().left) > 1;
    }).length;
    const widget = pane.querySelector(".setting-widget-color");
    const swatches = widget && widget.querySelector(".palette-swatches");
    const rowLayout = rows.map((row) => {
        const label = row.querySelector(".ui-field-label");
        const control = row.querySelector(".ui-field-control");
        const info = row.querySelector(".ui-field-info");
        const lr = label && label.getBoundingClientRect();
        const cr = control && control.getBoundingClientRect();
        const ir = info && info.getBoundingClientRect();
        return {
            h: Math.round(row.getBoundingClientRect().height),
            inline: lr && cr ? Math.abs(lr.top - cr.top) <= 8 : null,

            controlBasis: control ? getComputedStyle(control).flexBasis : null,
            labelTop: lr ? Math.round(lr.top) : null,
            labelRight: lr ? Math.round(lr.right) : null,
            labelLineTop: label && label.getClientRects().length ? Math.round(label.getClientRects()[label.getClientRects().length - 1].top) : null,
            infoTop: ir ? Math.round(ir.top) : null,
            infoLeft: ir ? Math.round(ir.left) : null,
        };
    });
    out[pane.dataset.case] = {
        columns: xs.size,
        split,
        aloneHeaders,
        topSpread: Math.round(topSpread * 10) / 10,
        loneLast,
        rows: rows.length,
        colWidth: Math.round(colWidth * 100) / 100,
        // "100%" is the stacked control (the narrow rule); an inline field control's own basis is "auto".
        basis: rows[0] ? getComputedStyle(rows[0].querySelector(".ui-field-control")).flexBasis : null,
        order: swatches ? getComputedStyle(swatches).order : null,
        cols: swatches ? getComputedStyle(swatches).getPropertyValue("--palette-cols").trim() : null,
        tops: items.slice(0, 3).map((el) => Math.round((el.getBoundingClientRect().top - pane.getBoundingClientRect().top) * 10) / 10),
        rowLayout,
    };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

interface Measured {
    columns: number;
    split: number;
    aloneHeaders: number;
    topSpread: number;
    loneLast: number;
    rows: number;
    colWidth: number;
    basis: string | null;
    order: string | null;
    cols: string | null;
    tops: number[];
    rowLayout: Array<{
        h: number;
        inline: boolean | null;

        controlBasis: string | null;
        labelTop: number | null;
        labelRight: number | null;
        labelLineTop: number | null;
        infoTop: number | null;
        infoLeft: number | null;
    }>;
}

async function measure(panes: string[]): Promise<Record<string, Measured>> {
    const html =
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${ui}\n${settings}\n${SCROLLBAR}</style>${panes.join("")}` +
        `<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
    return measureInBrowser<Record<string, Measured>>(BROWSER!, html, { width: 3600, height: 4000 });
}

// The spec's table (3.3): n columns from a pane width of n x 28rem; at Settings zoom z the pane's own width is the
// screen width divided by z.
const COUNTS: Array<[number, number, number]> = [
    // [pane width in screen px, Settings zoom, columns]
    [480, 1, 1],
    [895, 1, 1],
    [896, 1, 2],
    [1343, 1, 2],
    [1344, 1, 3],
    [1800, 1, 4],
    [2200, 1, 4],
    [3400, 1, 7],
    [900, 1.5, 1],
    [1400, 1.5, 2],
    [3400, 1.5, 5],
];

describe.skipIf(!BROWSER)("settings columns", () => {
    it("counts the columns from the pane's own width, at zoom 100% and 150%", async () => {
        const r = await measure(COUNTS.map(([w, z]) => pane(`w${w}z${z}`, w, z, flowSection())));
        for (const [w, z, columns] of COUNTS) {
            const m = r[`w${w}z${z}`];
            expect(m.columns, `${w}px at ${z * 100}%`).toBe(columns);
            // A column is never narrower than 26rem (416px) nor, with the gaps, wider than the pane's share of it.
            if (columns > 1) expect(m.colWidth).toBeGreaterThanOrEqual(416 - 0.5);
        }
    }, 60_000);

    it("never splits a row and never leaves a group header alone at the foot of a column", async () => {
        const widths = [896, 1344, 2200, 3400];
        const r = await measure(widths.map((w) => pane(`w${w}`, w, 1, flowSection(30))));
        for (const w of widths) {
            expect(r[`w${w}`].rows, `${w}px`).toBe(30);
            expect(r[`w${w}`].split, `${w}px: a row in two pieces`).toBe(0);
            expect(r[`w${w}`].aloneHeaders, `${w}px: a header ending a column`).toBe(0);
            expect(r[`w${w}`].topSpread, `${w}px: column tops level`).toBeLessThanOrEqual(1);
            expect(r[`w${w}`].loneLast, `${w}px: a group's last row alone at a column top`).toBe(0);
        }
    }, 60_000);

    it("keeps a single section in one column, capped at 720px from a pane of 1024px", async () => {
        const r = await measure([
            pane("single-480", 480, 1, flowSection(), "settings-section-body settings-section-body--single"),
            pane("single-3400", 3400, 1, flowSection(), "settings-section-body settings-section-body--single"),
        ]);
        expect(r["single-480"].columns).toBe(1);
        expect(r["single-3400"].columns).toBe(1);
        expect(r["single-3400"].colWidth).toBeLessThanOrEqual(720);
    }, 60_000);

    it("lays the widget-color swatches under the chip, and in fewer columns, as the row narrows", async () => {
        const body = (extra: string) =>
            field("Appearance", "Words", TOGGLE) +
            field("Widget colors", "Words", SWATCHES, "setting-row setting-row--indent") + extra;
        // One column of 700px: the row's content is 700 - 32 - 24 = 644px, over the 583px the swatches need beside the chip.
        // 1344px is three columns of about 435px: the row's content is about 387px, so the swatches wrap, in 8 columns.
        // 400px is the narrowest one-column pane: a content width of 344px.
        const r = await measure([pane("wide", 700, 1, body("")), pane("column", 1344, 1, body("")), pane("narrow", 400, 1, body(""))]);
        expect(r.wide.order).not.toBe("3");
        expect(r.column.order).toBe("3");
        expect(r.column.cols).toBe("8");
        expect(r.narrow.order).toBe("3");
    }, 60_000);

    // A narrow pane is exactly as it was, whatever the scrollbar takes: a control that needs the width takes its own
    // line when the pane is 479px or less, not when the row, which a classic scrollbar narrows, is 447px or less.
    it("gives a select the whole line at the pane's own 479px, with or without a scrollbar", async () => {
        const widths = [400, 479, 480, 483, 487, 494, 520];
        const r = await measure(
            widths.flatMap((w) => [
                pane(`plain${w}`, w, 1, flowSection(6)),
                pane(`bar${w}`, w, 1, flowSection(6), "settings-section-body", "classic-scrollbar"),
            ])
        );
        for (const w of widths) {
            const stacked = w <= 479 ? "100%" : "auto";
            expect(r[`plain${w}`].basis, `${w}px`).toBe(stacked);
            expect(r[`bar${w}`].basis, `${w}px with a scrollbar`).toBe(stacked);
        }
    }, 60_000);

    // The operator's report (2026-12-08, Settings > Paired devices at about 460px): a boolean row took three lines —
    // the label, the switch, then the (i) alone. A small control keeps the label's line at every width now; only a
    // control that needs the width takes a line of its own.
    it("keeps a switch and a number field on the label's line at every width, with the (i) on the label's last line", async () => {
        const body =
            compactField("Word wrap", TOGGLE) +
            compactField("Scrollback lines", NUMBER) +
            compactField("Font family", SELECT) +
            compactField("Allow other computers to watch agents here, and share terminals with paired devices", TOGGLE) +
            compactField("Auto-answer timeout", WIDE_NUMBER) +
            compactField("Bedrock region", WIDE_TEXT);
        const single = "settings-section-body settings-section-body--single";
        const r = await measure([
            pane("w260", 260, 1, body, single),
            pane("w360", 360, 1, body, single),
            pane("w470", 470, 1, body, single),
            pane("w900", 900, 1, body, single),
        ]);
        for (const w of ["w260", "w360", "w470", "w900"]) {
            expect(r[w].rowLayout[0].inline, `${w}: the switch is on the label's line`).toBe(true);
            // The mark never takes a line of its own: it sits on the label's last line, even when that line's last word
            // fills it (the look check, 2026-12-08). A mark wrapped alone would start a line of its own, a line height
            // below the label's last line.
            for (const [i, row] of r[w].rowLayout.entries()) {
                if (row.infoTop == null || row.labelLineTop == null) continue;
                expect(row.infoTop - row.labelLineTop, `${w} row ${i}: the (i) is not alone on its own line`).toBeLessThan(10);
            }

            // One line: the label's line box plus the row's 2px padding either side.
            expect(r[w].rowLayout[0].h, `${w}: the switch row is one line`).toBeLessThanOrEqual(30);
            expect(r[w].rowLayout[1].inline, `${w}: the number field is on the label's line`).toBe(true);
        }
        // A select needs the width: under 480px of pane it takes a line of its own; at 900 it sits beside its label.
        for (const w of ["w260", "w360", "w470"]) {
            expect(r[w].rowLayout[2].inline, `${w}: the select has its own line`).toBe(false);
            expect(r[w].rowLayout[2].controlBasis, `${w}: the select takes the width`).toBe("100%");
        }
        expect(r.w900.rowLayout[2].inline, "w900: the select is inline").toBe(true);
        // A heading that wraps keeps the mark on its last line, after the text — not out at the column's edge, which is
        // where a mark outside the heading would sit (the look check at 360 and 260 px, 2026-12-08).
        for (const w of ["w260", "w360"]) {
            const row = r[w].rowLayout[3];
            expect(row.controlBasis, `${w}: the switch stays on the heading's line`).not.toBe("100%");

            expect(row.infoTop!, `${w}: the mark is on a later line, after the wrapped text`).toBeGreaterThan(
                row.labelTop! + 8
            );
        }
        // A wide class on a number field is still a small field: it keeps the label's line. On a text field (a region,
        // an "auto" limit) it takes the line, like every text field under 480 px.
        expect(r.w360.rowLayout[4].controlBasis, "w360: a wide number field keeps the label's line").not.toBe("100%");
        expect(r.w360.rowLayout[5].controlBasis, "w360: a wide text field takes the line").toBe("100%");
    }, 60_000);

    it("keeps the rows above a row that grows where they were", async () => {
        const plain = flowSection(12);
        const grown = plain.replace("Setting 3</label></div>", "Setting 3</label></div><div style='height:60px'></div>");
        const r = await measure([pane("plain", 1344, 1, plain), pane("grown", 1344, 1, grown)]);
        expect(r.grown.tops).toEqual(r.plain.tops);
    }, 60_000);
});
