// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A canvas tile keeps its fixed layout footprint (TILE_W x TILE_H = 144 x 76) whatever it
 * shows: a long custom label, a long summary, and a live status row. Auto layout places
 * wrapped rows at that height, so a tile that grew would overlap the row below. Measured in
 * a real browser with the positions the layout engine gives a chain in a narrow pane.
 *
 * Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import ELK from "elkjs/lib/elk.bundled.js";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";

import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../agent/components/layout-browser";
import { layoutGraph } from "./drone-layout";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "drone-view.scss")).css;

const TOKENS = `:root{
  --main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#444;
  --main-bg-color:#111;--error-bg:#3a1d1d;--error-text-color:#eb755d;--warning-text-color:#e0b000;
  --success-text-color:#58c142;--hover-bg-color:#333;--tint-3:rgba(255,255,255,.08);
  --text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--text-md:14px;
  --font-sans:Arial,sans-serif;--font-mono:Consolas,monospace;--space-2:8px;--space-3:12px;--space-4:16px;--space-5:20px;
  --z-drone-banner:2;--z-drone-controls:3;--z-drone-run-panel:4;--z-over-badge:5;--z-drone-editor:6;
  --duration-decorative-instant:0ms;--ease-standard:linear;
}
*{box-sizing:border-box}
body{margin:0;background:#000;color:#ddd;font:13px Arial,sans-serif}
button,input{font:12px Arial,sans-serif}`;

const TILE = { width: 144, height: 76 };
const LONG_LABEL = "Summarise every open pull request and list the ones waiting on review for more than three days";
const LONG_WORD = "a-very-long-unbroken-identifier-used-as-a-label-inside-the-drone-tile-without-any-spaces-at-all";
const LONG_SUMMARY = "to the release crew · pass the whole checklist and wait for the person to approve the run before it starts";

interface TileCase {
    label: string;
    summary: string;
    status?: string;
    selected?: boolean;
}

const TILES: TileCase[] = [
    { label: "Task", summary: "Nightly digest" },
    { label: LONG_LABEL, summary: LONG_SUMMARY, status: "Running" },
    { label: LONG_WORD, summary: LONG_SUMMARY },
    { label: "Notify", summary: "to the release crew", status: "Waiting for you" },
    { label: "Task", summary: "Nightly digest", selected: true },
];

function tileHtml(t: TileCase, i: number): string {
    const status = t.status
        ? `<div class="drone-node-statusrow"><span class="drone-node-status drone-node-status--running">${t.status}</span></div>`
        : "";
    const editor = t.selected
        ? `<div class="drone-node-editor" style="left:160px;top:0;height:120px"><div class="drone-node-fields">fields</div></div>`
        : "";
    return `<div class="drone-node" data-tile="${i}" style="left:12px;top:12px;--block-color:#3b82f6">
<header class="drone-node-header"><span class="drone-node-emoji">◆</span><span class="drone-node-label">${t.label}</span><span class="drone-node-close">×</span></header>
${status}
<div class="drone-node-summary">${t.summary}</div>
${editor}
</div>`;
}

const MEASURE = `
const out = {};
const tiles = [...document.querySelectorAll(".drone-node")];
out.tiles = tiles.map((tile) => {
  const r = tile.getBoundingClientRect();
  const box = (sel) => { const el = tile.querySelector(sel); if (!el) return null; const b = el.getBoundingClientRect(); return { top: b.top, bottom: b.bottom, left: b.left, right: b.right, width: b.width, height: b.height }; };
  const label = tile.querySelector(".drone-node-label");
  const summary = tile.querySelector(".drone-node-summary");
  const cs = getComputedStyle(tile);
  return {
    rect: { top: r.top, bottom: r.bottom, left: r.left, right: r.right, width: r.width, height: r.height },
    overflow: { x: cs.overflowX, y: cs.overflowY },
    header: box(".drone-node-header"),
    status: box(".drone-node-statusrow"),
    summary: box(".drone-node-summary"),
    label: box(".drone-node-label"),
    labelStyle: { whiteSpace: getComputedStyle(label).whiteSpace, overflow: getComputedStyle(label).overflow, textOverflow: getComputedStyle(label).textOverflow },
    summaryStyle: { overflowY: getComputedStyle(summary).overflowY },
  };
});
const editor = document.querySelector(".drone-node-editor");
if (editor) {
  const b = editor.getBoundingClientRect();
  const hit = document.elementFromPoint(Math.round(b.left + 10), Math.round(b.top + 10));
  out.editor = { left: b.left, top: b.top, width: b.width, height: b.height, hitInsideEditor: !!(hit && editor.contains(hit)) };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

interface TileMeasured {
    rect: { top: number; bottom: number; left: number; right: number; width: number; height: number };
    overflow: { x: string; y: string };
    header: { top: number; bottom: number; left: number; right: number; width: number; height: number } | null;
    status: { top: number; bottom: number; left: number; right: number; width: number; height: number } | null;
    summary: { top: number; bottom: number; left: number; right: number; width: number; height: number } | null;
    label: { top: number; bottom: number; left: number; right: number; width: number; height: number };
    labelStyle: { whiteSpace: string; overflow: string; textOverflow: string };
    summaryStyle: { overflowY: string };
}

interface Measured {
    tiles: TileMeasured[];
    editor?: { left: number; top: number; width: number; height: number; hitInsideEditor: boolean };
}

let measured: Measured = { tiles: [] };

beforeAll(async () => {
    if (!BROWSER) return;
    const elk = new ELK();
    const nodes = TILES.map((_, i) => ({ id: `n${i}` }));
    const edges = nodes.slice(1).map((_, i) => ({ id: `e${i}`, source: `n${i}`, target: `n${i + 1}` }));
    const placed = await layoutGraph(elk, { nodes, edges, tile: TILE, wrapWidth: 168 });
    const html = TILES.map((t, i) => {
        const p = placed.positions[`n${i}`];
        return tileHtml(t, i).replace('style="left:12px;top:12px;', `style="left:${p.x}px;top:${p.y}px;`);
    }).join("");
    const body = `<div class="case" style="position:relative;width:168px;height:${placed.height + 24}px">${html}</div>`;
    measured = await measureInBrowser<Measured>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${body}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 460, height: 760 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("Drone canvas tiles in Auto wrapped rows", () => {
    it("keep the fixed 144x76 footprint with long labels, summaries and live status rows", () => {
        expect(measured.tiles).toHaveLength(TILES.length);
        for (const [i, m] of measured.tiles.entries()) {
            expect(m.rect.width, `tile ${i} width`).toBeCloseTo(TILE.width, 0);
            expect(m.rect.height, `tile ${i} height`).toBeCloseTo(TILE.height, 0);
            // The overlay panel is absolutely positioned beside the tile; the tile must not clip it.
            expect(m.overflow.x, `tile ${i} overflow`).toBe("visible");
            expect(m.overflow.y, `tile ${i} overflow`).toBe("visible");
        }
    });

    it("keeps header, status row and summary inside the tile bounds", () => {
        for (const [i, m] of measured.tiles.entries()) {
            for (const child of [m.header, m.status, m.summary]) {
                if (!child) continue;
                expect(child.top, `tile ${i} child top`).toBeGreaterThanOrEqual(m.rect.top - 0.5);
                expect(child.bottom, `tile ${i} child bottom`).toBeLessThanOrEqual(m.rect.bottom + 0.5);
                expect(child.left, `tile ${i} child left`).toBeGreaterThanOrEqual(m.rect.left - 0.5);
                expect(child.right, `tile ${i} child right`).toBeLessThanOrEqual(m.rect.right + 0.5);
            }
        }
    });

    it("ellipsises the label to one line and clamps the summary, with the status row still readable", () => {
        // Tile 1: long label, summary and a status row.
        const long = measured.tiles[1];
        expect(long.labelStyle.whiteSpace).toBe("nowrap");
        expect(long.labelStyle.overflow).toBe("hidden");
        expect(long.labelStyle.textOverflow).toBe("ellipsis");
        expect(long.label.height).toBeLessThanOrEqual(16);
        expect(long.status).not.toBeNull();
        expect(long.status!.height).toBeGreaterThan(8);
        expect(long.summary!.height).toBeLessThanOrEqual(22);
        // Tile 2: long unbroken identifier, no status row: summary may use two lines.
        const unbroken = measured.tiles[2];
        expect(unbroken.label.height).toBeLessThanOrEqual(16);
        expect(unbroken.header!.right).toBeLessThanOrEqual(unbroken.rect.right + 0.5);
        expect(unbroken.summary!.height).toBeLessThanOrEqual(36);
    });

    it("never overlaps the next wrapped row", () => {
        for (let i = 0; i + 1 < measured.tiles.length; i++) {
            expect(measured.tiles[i].rect.bottom, `tile ${i} overlaps tile ${i + 1}`).toBeLessThanOrEqual(
                measured.tiles[i + 1].rect.top + 0.5
            );
        }
        // The wrapped rows actually wrapped (positions from the engine in a 168 px pane).
        expect(measured.tiles[1].rect.top).toBeGreaterThan(measured.tiles[0].rect.bottom);
    });

    it("does not clip a selected node's editor overlay beside the tile", () => {
        expect(measured.editor).toBeDefined();
        expect(measured.editor!.width).toBeGreaterThan(0);
        expect(measured.editor!.hitInsideEditor).toBe(true);
        expect(measured.editor!.left).toBeGreaterThan(measured.tiles[4].rect.left + TILE.width);
    });
});
