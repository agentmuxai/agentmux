// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Vault list's entry rows, measured in a real browser across the widths a pane can have, at 100% and 150% pane zoom
 * (vault-view.scss: the chip and label on the first line, everything else right-aligned on the second). Compiles the real
 * `vault-view.scss` and the shared manager chrome, and draws rows with the markup of `EntryRow` (vault-entries.tsx) with made-up
 * entries only: a short label, a long label, an unbroken variable name, a card with a brand pill, rows with status pills and
 * an agents count. The pane's zoom is put on `.vault-view` the way the pane does, and the list's width is given inside it.
 * Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */
import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const loadPaths = [join(__dirname, "../../..")];
const css = [join(__dirname, "vault-view.scss"), join(__dirname, "../warden-shared/warden-manager-chrome.scss")]
    .map((f) => sass.compile(f, { loadPaths }).css)
    .join("\n");

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--warning-text-color:#e0a030;--border-color:#333;--main-bg-color:#222;
--font-sans:Arial,sans-serif;--font-mono:monospace;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--leading-tight:1.2;
--space-1:4px;--space-2:8px;--space-3:12px;--radius-full:999px;--radius-sm:3px;--radius-md:3px}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}.case{margin:0 0 8px}
.vault-view{height:auto !important}.vault-list{height:auto !important}.vault-list__sections{overflow:visible !important}
.ui-pill{display:inline-flex;align-items:center;padding:0 8px;border:1px solid transparent;border-radius:999px;font-size:11px}
.ui-button{display:inline-block;width:18px;height:18px;padding:0;border:1px solid #444;background:#2a2a2a;color:#ddd}`;

const PILL = (text: string) => `<span class="ui-pill vault-status-pill">${text}</span>`;
const COUNT = `<span class="vault-agents-count"><i class="fa-solid fa-robot"></i><span class="vault-sr-only">3 standing grants</span><span>3</span></span>`;

interface Row {
    label: string;
    subtitle: string;
    pills: string[];
    /** The value cell's own markup, when it is not just the masked digits. */
    value?: string;
    count?: boolean;
    linked?: boolean;
    /** A passkey set under its login (vault-passkey-groups.ts). */
    under?: boolean;
}

const ROWS: Row[] = [
    { label: "Example API key", subtitle: "Example · EXAMPLE_API_KEY", pills: [], count: true },
    {
        label: "A long descriptive label for a made-up service account key",
        subtitle: "A made-up service account with a long name that runs to several words · SERVICE_ACCOUNT_KEY",
        pills: ["Proposal waiting", "Expires in 3 days"],
        count: true,
    },
    { label: "EXAMPLE_ENVIRONMENT_VARIABLE_NAME_FOR_TESTING", subtitle: "https://example.com/a/very/long/path/with-no-spaces-in-it-at-all-0003", pills: [] },
    // A card: the brand's pill before the masked digits (EntryValue, vault-entries.tsx).
    {
        label: "Example team card",
        subtitle: "American Express · Example Team · exp 04/27",
        pills: ["Default"],
        value: `<span class="ui-pill">American Express</span> <span class="vault-last-four">•••• 4321</span>`,
        count: true,
    },
    // A linked entry's two badges (LinkedBadges, vault-linked.tsx).
    { label: "Example linked key", subtitle: "Example", pills: [], linked: true },
    // A passkey under the login of its account: set in a step, with a line down its left side.
    { label: "Example passkey", subtitle: "pat@example.test · accounts.example.test", pills: [], under: true },
    { label: "A second passkey with a long made-up label that has to wrap beside its chip", subtitle: "pat@example.test · accounts.example.test", pills: [], under: true },
];

function row(r: Row): string {
    const pills = r.pills.length ? `<span class="vault-status-pills">${r.pills.map(PILL).join("")}</span>` : "";
    const badges = r.linked ? `<span class="vault-linked-badges">${PILL("Managed in an example secrets manager")}${PILL("Readable outside the Vault")}</span>` : "";
    return (
        `<tr${r.under ? ' class="vault-entry-under"' : ""}><td class="vault-entry-main"><div class="vault-entry-zone"><span class="vault-entry-title"><span class="vault-kind-chip"><i class="fa-solid fa-key"></i></span>` +
        `<span class="vault-entry-label">${r.label}</span></span></div></td>` +
        `<td class="vault-entry-meta"><div class="warden-manager-dim vault-entry-subtitle">${r.subtitle}</div>${pills}${badges}</td>` +
        `<td class="warden-manager-mono vault-value">${r.value ?? '<span class="vault-last-four">•••• 4321</span>'}${r.count ? COUNT : ""}</td>` +
        `<td class="vault-actions">${'<button class="ui-button" aria-label="x"></button>'.repeat(3)}</td></tr>`
    );
}

/** A list `width` px wide inside a pane zoomed `zoom`: the rows in one section. */
function pane(id: string, width: number, zoom: number): string {
    const rows = ROWS.map(row).join("");
    return (
        `<div class="case" id="${id}"><div class="vault-container" style="width:${width}px"><div class="vault-view" style="zoom:${zoom};width:${width / zoom}px">` +
        `<div class="vault-list"><div class="vault-list__sections"><section class="vault-section vault-section--api-keys">` +
        `<div class="vault-section__head"><span class="vault-section__label">API keys</span></div><div class="vault-section__body">` +
        `<table class="warden-manager-table vault-table vault-entry-table">` +
        `<thead class="vault-entry-columns"><tr><th>Label</th><th>Details</th><th>Value</th><th></th></tr></thead>` +
        `<tbody>${rows}</tbody></table></div></section></div></div></div></div></div>`
    );
}

// The widths from the least the list supports (160px inside the zoom) to very wide, at 100% and 150%.
const WIDTHS = [160, 240, 320, 500, 640, 700, 830, 1000, 1400, 2000];
const ZOOMS = [1, 1.5];
const CASES: Array<[number, number]> = ZOOMS.flatMap((z) => WIDTHS.map((w): [number, number] => [w, z]));
const key = (w: number, z: number) => `w${w}z${z}`;

const MEASURE = `
const result = {};
try {
for (const c of document.querySelectorAll('.case')) {
  const view = c.querySelector('.vault-view');
  const zoom = parseFloat(view.style.zoom) || 1;
  const table = c.querySelector('.vault-entry-table');
  const fs = parseFloat(getComputedStyle(table).fontSize);
  const box = c.querySelector('.vault-container').getBoundingClientRect();
  const rows = [...c.querySelectorAll('tbody tr')].map((tr) => {
    const label = tr.querySelector('.vault-entry-label');
    const lh = parseFloat(getComputedStyle(label).lineHeight) || fs * 1.3;
    const buttons = [...tr.querySelectorAll('.vault-actions .ui-button')].map((b) => b.getBoundingClientRect());
    const value = tr.querySelector('.vault-value');
    const rect = tr.getBoundingClientRect();
    const style = getComputedStyle(tr);
    const inner = rect.width - (parseFloat(style.paddingLeft) + parseFloat(style.paddingRight)) * zoom;
    const chip = tr.querySelector('.vault-kind-chip').getBoundingClientRect();
    const title = label.getBoundingClientRect();
    const middle = (el) => { const r = el.getBoundingClientRect(); return (r.top + r.bottom) / 2 / zoom; };
    const second = [tr.querySelector('.vault-entry-subtitle'), value, tr.querySelector('.vault-actions')].map(middle);
    let ragged = 0;
    for (const group of tr.querySelectorAll('.vault-status-pills, .vault-linked-badges')) {
      const lines = new Map();
      for (const pill of group.children) { const r = pill.getBoundingClientRect(); const k = Math.round(r.top); lines.set(k, Math.max(lines.get(k) ?? 0, r.right)); }
      for (const right of lines.values()) ragged = Math.max(ragged, (group.getBoundingClientRect().right - right) / zoom);
    }
    return {
      ragged,
      height: rect.height / zoom,
      titleShort: (inner - tr.querySelector('.vault-entry-main').getBoundingClientRect().width) / zoom,
      beside: title.left >= chip.right && title.top < chip.bottom && title.bottom > chip.top,
      belowTitle: Math.min(...second) - tr.querySelector('.vault-entry-main').getBoundingClientRect().bottom / zoom,
      spread: Math.max(...second) - Math.min(...second),
      actionsGap: (rect.right - parseFloat(style.paddingRight) * zoom - Math.max(...buttons.map((b) => b.right))) / zoom,
      labelHeight: label.getBoundingClientRect().height / zoom,
      lineHeight: lh,
      buttonLines: new Set(buttons.map((b) => Math.round(b.top))).size,
      buttonsRight: buttons.length ? Math.max(...buttons.map((b) => b.right)) - box.right : -999,
      buttonsLeft: buttons.length ? Math.min(...buttons.map((b) => b.left)) - box.left : 999,
      valueOverflow: (value.scrollWidth - value.clientWidth) / zoom,
      chipSize: tr.querySelector('.vault-kind-chip').getBoundingClientRect().width / zoom,
      under: tr.classList.contains('vault-entry-under'),
      chipLeft: (tr.querySelector('.vault-kind-chip').getBoundingClientRect().left - tr.getBoundingClientRect().left) / zoom,
      lineWidth: getComputedStyle(tr).boxShadow !== 'none' ? 1 : 0,
    };
  });
  const body = c.querySelector('.vault-section__body');
  result[c.id] = { fs, rows, sideways: Math.max(body.scrollWidth - body.clientWidth, c.querySelector('.vault-view').scrollWidth - c.querySelector('.vault-view').clientWidth) };
}
} catch (e) { result.error = String(e && e.stack || e); }
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    fs: number;
    sideways: number;
    rows: Array<{
        height: number;
        ragged: number;
        titleShort: number;
        beside: boolean;
        belowTitle: number;
        spread: number;
        actionsGap: number;
        labelHeight: number;
        lineHeight: number;
        buttonLines: number;
        buttonsRight: number;
        buttonsLeft: number;
        valueOverflow: number;
        chipSize: number;
        under: boolean;
        chipLeft: number;
        lineWidth: number;
    }>;
}

let measured: Record<string, Measured> = {};

beforeAll(async () => {
    if (!BROWSER) return;
    const html = CASES.map(([w, z]) => pane(key(w, z), w, z)).join("");
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${html}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 2100, height: 4000 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("Vault entry rows across widths", () => {
    it("never scrolls the list sideways", () => {
        for (const [w, z] of CASES) expect(measured[key(w, z)].sideways, `${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
    });

    it("gives the chip and label the whole first line, side by side", () => {
        // Under 160px of list the pane says it is too narrow and draws no rows (vault-view.scss, `vault-pane`).
        for (const [w, z] of CASES.filter(([cw, cz]) => cw / cz >= 160)) {
            for (const r of measured[key(w, z)].rows) {
                expect(Math.abs(r.titleShort), `title cell's width at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
                expect(r.beside, `chip beside the label at ${w}px, zoom ${z}`).toBe(true);
            }
        }
    });

    it("keeps a short label on one or two lines, and a row from standing hundreds of pixels tall, from 240px up", () => {
        for (const [w, z] of CASES.filter(([cw]) => cw >= 240)) {
            const r = measured[key(w, z)].rows[0];
            expect(r.labelHeight, `short label at ${w}px, zoom ${z}`).toBeLessThanOrEqual(r.lineHeight * 2.2);
            expect(r.height, `short entry's row at ${w}px, zoom ${z}`).toBeLessThanOrEqual(13 * measured[key(w, z)].fs);
        }
    });

    it("sets a passkey under its login: its chip is further in than the login's, and a line runs down the row", () => {
        for (const [w, z] of CASES.filter(([cw, cz]) => cw / cz >= 160)) {
            const rows = measured[key(w, z)].rows;
            const login = rows.find((r) => !r.under)!;
            const passkeys = rows.filter((r) => r.under);
            expect(passkeys.length, `passkey rows at ${w}px, zoom ${z}`).toBe(2);
            for (const r of passkeys) {
                expect(r.chipLeft - login.chipLeft, `indent at ${w}px, zoom ${z}`).toBeGreaterThanOrEqual(10);
                expect(r.lineWidth, `the line at ${w}px, zoom ${z}`).toBeGreaterThanOrEqual(1);
            }
        }
    });

    it("keeps the kind chip square and the size of its icon, never squeezed by a long label", () => {
        for (const [w, z] of CASES.filter(([cw, cz]) => cw / cz >= 160)) {
            const m = measured[key(w, z)];
            for (const r of m.rows) expect(r.chipSize, `chip at ${w}px, zoom ${z}`).toBeGreaterThanOrEqual(1.5 * m.fs);
        }
    });

    it("keeps the row's three buttons on one line inside the list's box", () => {
        for (const [w, z] of CASES) {
            for (const r of measured[key(w, z)].rows) {
                expect(r.buttonLines, `buttons' lines at ${w}px, zoom ${z}`).toBe(1);
                expect(r.buttonsRight, `buttons' right edge at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
                expect(r.buttonsLeft, `buttons' left edge at ${w}px, zoom ${z}`).toBeGreaterThanOrEqual(-1);
            }
        }
    });

    it("keeps a card's brand and masked digits inside the value cell, wrapping between them when it must", () => {
        for (const [w, z] of CASES.filter(([cw, cz]) => cw / cz >= 160)) {
            for (const r of measured[key(w, z)].rows) expect(r.valueOverflow, `value cell at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
        }
    });

    it("puts everything else under the label, ending at the row's right edge", () => {
        for (const [w, z] of CASES.filter(([cw, cz]) => cw / cz >= 160)) {
            for (const r of measured[key(w, z)].rows) {
                expect(r.belowTitle, `second line at ${w}px, zoom ${z}`).toBeGreaterThanOrEqual(0);
                expect(Math.abs(r.actionsGap), `buttons at the right at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
            }
        }
    });

    it("wraps a pill group against the right edge, line by line", () => {
        for (const [w, z] of CASES.filter(([cw, cz]) => cw / cz >= 160)) {
            for (const r of measured[key(w, z)].rows) expect(r.ragged, `pill lines at ${w}px, zoom ${z}`).toBeLessThanOrEqual(1);
        }
    });

    it("keeps the second line to one line where there is room for it", () => {
        for (const [w, z] of CASES.filter(([cw, cz]) => cw / cz >= 640)) {
            const r = measured[key(w, z)].rows[0];
            expect(r.spread, `subtitle, value and buttons level at ${w}px, zoom ${z}`).toBeLessThanOrEqual(2);
        }
    });
});
