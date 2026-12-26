// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * My Agents tile layout, measured in a real browser.
 *
 * jsdom has no layout, so the bug this guards (the chevron and the panel it
 * opens landing at the bottom of the tallest tile in the row instead of at the
 * bottom of their own tile) cannot be seen by any DOM or class-name assertion.
 * This test renders the real `MyAgentsList` markup, compiles the real
 * `_recent-sessions.scss`, loads both in headless Chromium (Chrome or Edge,
 * whichever is installed) and measures the result.
 *
 * It skips, rather than fails, on a machine with no usable browser
 * (layout-browser.ts findBrowser: on macOS, Chrome's headless shell only).
 */

import { cleanup, render, screen } from "@solidjs/testing-library";
import { join } from "node:path";
import * as sass from "sass";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";

import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "./layout-browser";
import { MyAgentsList } from "./MyAgentsList";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListRecentSessionsCommand: vi.fn() } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
// A fixed-size box where the 40 px provider logo goes, so the tile has its real
// icon column.
vi.mock("@/element/DualProviderLogo", () => ({
    DualProviderLogo: (props: { class?: string }) => <span class={props.class} style={{ width: "40px", height: "40px" }} />,
}));

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

/** The app's design tokens that the tile CSS reads, with their real values. */
const TOKENS = `:root{
  --space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;
  --text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;
  --main-text-color:#e0e0e0;--secondary-text-color:#9a9a9a;--border-color:#444;
  --accent-color:#58c142;--error-color:#f87171;--modal-bg-color:#222;
  --z-over-content:1;--z-exiting-row:4;
}
body{margin:0;background:#111;font-family:sans-serif}`;

/** Runs in the page: measures every tile and what a click at three points would hit. */
const MEASURE = `
const box = (el) => { if (!el) return null; const r = el.getBoundingClientRect(); return { top: r.top, bottom: r.bottom, left: r.left, right: r.right, height: r.height, width: r.width }; };
const hitAt = (x, y) => { const el = document.elementFromPoint(x, y); return el ? (el.closest('.agent-recent-sessions-menu-toggle') ? 'toggle' : el.closest('.agent-recent-sessions-entry') ? 'entry' : el.className || el.tagName) : null; };
const centre = (r) => [(r.left + r.right) / 2, (r.top + r.bottom) / 2];
const tiles = [...document.querySelectorAll('.agent-recent-sessions-row')].map((li) => {
  const entry = li.querySelector('.agent-recent-sessions-entry');
  const toggle = li.querySelector('.agent-recent-sessions-menu-toggle');
  const stamps = li.querySelector('.agent-recent-sessions-timestamps');
  const liBox = box(li), toggleBox = box(toggle), stampsBox = box(stamps);
  const seatEl = li.querySelector('.agent-seat-badge');
  return {
    name: li.querySelector('.agent-recent-sessions-name')?.textContent,
    seat: seatEl ? { ...box(seatEl), scrollWidth: seatEl.scrollWidth, clientWidth: seatEl.clientWidth, display: getComputedStyle(seatEl).display, overflowX: getComputedStyle(seatEl).overflowX, textOverflow: getComputedStyle(seatEl).textOverflow } : null,
    li: liBox, entry: box(entry), line: box(li.querySelector('.agent-recent-sessions-line1')), toggle: toggleBox, stamps: stampsBox,
    liBorderTop: parseFloat(getComputedStyle(li).borderTopWidth),
    hitCentre: hitAt(...centre(liBox)),
    hitStamps: stampsBox ? hitAt(...centre(stampsBox)) : null,
    hitToggle: hitAt(...centre(toggleBox)),
  };
});
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(tiles);
document.body.appendChild(out);`;

interface Box {
    top: number;
    bottom: number;
    left: number;
    right: number;
    height: number;
    width: number;
}
interface Tile {
    name: string;
    seat: (Box & { scrollWidth: number; clientWidth: number; display: string; overflowX: string; textOverflow: string }) | null;
    li: Box;
    entry: Box;
    line: Box;
    toggle: Box;
    stamps: Box | null;
    liBorderTop: number;
    hitCentre: string;
    hitStamps: string | null;
    hitToggle: string;
}

function measureTiles(bodyHtml: string): Promise<Tile[]> {
    // The tag's own styles too: a seat badge is a `.ui-tag` (a flex box that does not clip its own text).
    const css =
        sass.compile(join(__dirname, "..", "styles", "_recent-sessions.scss")).css +
        sass.compile(join(__dirname, "..", "..", "..", "element", "ui", "tag.scss")).css;
    return measureInBrowser<Tile[]>(
        BROWSER!,
        // The last tile (the long seat) is a narrow one, as in a narrow Agent pane, so the seat has to be cut.
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}\n.agent-recent-sessions-row:last-child{max-width:240px}</style>` +
            `<div class="agent-view" style="width:1000px;padding:16px"><div class="agent-picker">${bodyHtml}</div></div>` +
            `<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 1100, height: 1200 }
    );
}

/** Tiles whose heights differ: a three-line summary, none, one line, and a sandbox badge. */
const rows = [
    {
        instance_id: "a",
        instance_name: "Long summary",
        definition_id: "def-a",
        preview: "word ".repeat(120),
        identity_name: "work@example.com",
        node_count: 40,
    },
    {
        instance_id: "b",
        instance_name: "Empty",
        definition_id: "def-b",
        preview: "",
        identity_name: "",
        node_count: 0,
        has_snapshot: false,
    },
    {
        instance_id: "c",
        instance_name: "Short",
        definition_id: "def-c",
        preview: "one line",
        identity_name: "No auth",
        node_count: 3,
    },
    {
        instance_id: "d",
        instance_name: "Sandboxed",
        definition_id: "def-d",
        preview: "word ".repeat(22),
        identity_name: "work@example.com",
        node_count: 9,
        agent_type: "container",
    },
    {
        instance_id: "e",
        instance_name: "Long seat",
        definition_id: "def-e",
        preview: "one line",
        identity_name: "work@example.com",
        node_count: 1,
        // The longest qualifier the host accepts (40 characters).
        seat: { role: "leader", qualifier: "Linux and a very long qualifier to cut ", lead: null, area: null },
    },
];

let tiles: Tile[] = [];

describe.skipIf(!BROWSER)("My Agents tile layout (real browser)", () => {
    beforeAll(async () => {
        const { RpcApi } = await import("@/app/store/rpc-api");
        // One clock reading for the whole fixture. The list shows the most recently used agent first, so a time read
        // afresh for each row (`Date.now()` inside the map) differs by a millisecond whenever the clock ticks between
        // two rows, and a slow machine then lists the rows in another order: the last row is no longer the narrow
        // "Long seat" one, and every measurement is of a different layout. Each row is a minute older than the one
        // before it, so the order is the order they are written in, never left to a tie.
        const now = Date.now();
        vi.mocked(RpcApi.ListRecentSessionsCommand).mockResolvedValue({
            rows: rows.map((r, i) => ({
                provider: "claude",
                definition_name: "Claude Code",
                working_directory: "/tmp",
                identity_id: "id",
                memory_id: "m",
                memory_name: "m",
                block_id_hint: "blk",
                last_active_at: now - 60_000 * (i + 1),
                has_snapshot: true,
                agent_created_at: now - 7_776_000_000,
                started_at: now - 3_600_000,
                ...r,
            })),
            degraded: [],
        } as never);
        render(() => <MyAgentsList onReattach={() => {}} />);
        await screen.findAllByTestId("agent-my-agents-entry");
        tiles = await measureTiles(document.body.innerHTML);
    }, 90_000);

    afterEach(() => {});
    afterAll(() => cleanup());

    it("measures every tile, in the order the fixture is written in (the narrow tile is last)", () => {
        expect(tiles.map((t) => t.name)).toEqual(rows.map((r) => r.instance_name));
    });

    it("a long seat tag stays inside its tile and is cut with an ellipsis, its text inside its own outline", () => {
        const t = tiles.find((x) => x.name === "Long seat")!;
        expect(t.seat, "the seat badge is drawn").not.toBeNull();
        expect(t.seat!.right).toBeLessThanOrEqual(t.li.right);
        // The name's line, not the name's button: a runtime badge can share that line with the button, and the seat then
        // takes the next one at the line's full width.
        expect(t.seat!.right, "the badge never passes its line").toBeLessThanOrEqual(t.line.right);
        // The seat is too long for the tile, and its text is clipped to the badge with an ellipsis instead of running on
        // past the outline. A flex box does not clip its own text, so the badge has to be a block that does.
        expect(t.seat!.scrollWidth).toBeGreaterThan(t.seat!.clientWidth);
        expect(t.seat!.display).toBe("block");
        expect(t.seat!.overflowX).toBe("hidden");
        expect(t.seat!.textOverflow).toBe("ellipsis");
    });

    it("the grid item owns the tile's border, so anything positioned against it is positioned against the visible tile", () => {
        for (const t of tiles) expect(t.liBorderTop, t.name).toBeGreaterThan(0);
    });

    it("the tiles really differ in content height, and tiles sharing a grid row are the same height", () => {
        // Two columns at the 1000 px fixture width: tiles 0+1 share a row, 2+3 share a row.
        expect(tiles[0].li.top).toBeCloseTo(tiles[1].li.top, 0);
        expect(tiles[2].li.top).toBeCloseTo(tiles[3].li.top, 0);
        expect(tiles[2].li.top).toBeGreaterThan(tiles[0].li.bottom - 1);
        expect(tiles[0].li.height).toBeCloseTo(tiles[1].li.height, 0);
        expect(tiles[2].li.height).toBeCloseTo(tiles[3].li.height, 0);
        // The two rows differ from each other, so the fixture exercises varying heights.
        expect(Math.abs(tiles[0].li.height - tiles[2].li.height)).toBeGreaterThan(10);
    });

    it("the chevron sits inside its own tile, the same distance from the bottom on every tile", () => {
        // The tiles of the original fixture; the long-seat tile is in the fixture for its own test above.
        const plain = tiles.filter((t) => t.name !== "Long seat");
        const gaps = plain.map((t) => t.li.bottom - t.toggle.bottom);
        for (const [i, t] of plain.entries()) {
            expect(t.toggle.top, t.name).toBeGreaterThanOrEqual(t.li.top);
            expect(t.toggle.right, t.name).toBeLessThanOrEqual(t.li.right);
            expect(gaps[i], t.name).toBeGreaterThanOrEqual(0);
            expect(gaps[i], t.name).toBeLessThanOrEqual(24);
            expect(gaps[i], t.name).toBeCloseTo(gaps[0], 0);
        }
    });

    it("the chevron shares a row with the timestamps instead of floating over padding", () => {
        for (const t of tiles) {
            if (!t.stamps) continue;
            const chevronMid = (t.toggle.top + t.toggle.bottom) / 2;
            const stampsMid = (t.stamps.top + t.stamps.bottom) / 2;
            expect(Math.abs(chevronMid - stampsMid), t.name).toBeLessThanOrEqual(2);
            expect(t.stamps.right, t.name).toBeLessThanOrEqual(t.toggle.left + 1);
        }
    });

    it("a click anywhere on the tile, timestamps included, lands on the open button; the chevron stays its own control", () => {
        for (const t of tiles) {
            expect(t.hitCentre, t.name).toBe("entry");
            if (t.hitStamps !== null) expect(t.hitStamps, t.name).toBe("entry");
            expect(t.hitToggle, t.name).toBe("toggle");
        }
    });
});

const NARROW_TOKENS = `:root{
  --space-0-5:2px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;
  --text-2xs:10px;--text-3xs:9px;--text-xs:11px;--text-sm:12px;--text-base:13px;--text-item-name:13px;
  --main-text-color:#e0e0e0;--secondary-text-color:#9a9a9a;--border-color:#444;--main-bg-color:#111;
  --accent-color:#58c142;--highlight-bg-color:#222;--error-color:#f87171;--modal-bg-color:#222;
  --success-bg-strong:#3b404b;--success-text-color:#f2f4f8;--warning-bg-strong:#3a2d08;--warning-text-color:#e0b956;
  --z-over-content:1;--z-exiting-row:4;--radius-sm:4px;
  --ui-height:22px;--ui-pad-x:8px;--ui-pad-y:3px;--ui-font-size:11px;--ui-font-weight:400;--ui-gap:4px;--ui-icon-size:11px;
  --leading-tight:1.2;--cursor-interactive:pointer;--ui-fg:#e0e0e0;--ui-fg-hover:#fff;--ui-line:#444;--ui-line-hover:#666;
  --ui-bg:transparent;--ui-bg-hover:#222;--ui-tone:transparent;--ui-tint-hover:0.1;--duration-decorative-instant:0s;--ease-standard:linear;
}
body{margin:0;background:#111;font-family:sans-serif}`;

const NARROW_COPY =
    `<div class="agent-picker-templates-header"><span>On this computer (Omarchy)</span></div>` +
    `<p class="agent-picker-templates-hint">Agents Omarchy installed on this computer that AgentMux can run. A card here runs the copy already on this computer.</p>` +
    `<div class="agent-picker-templates-header"><span>New Agent</span></div>` +
    `<div class="agent-picker-templates-intro"><div><p>Your agents work in a <strong>software factory</strong>.</p>` +
    `<ul><li>A <strong>specialist</strong> looks after one area, such as releases or design.</li></ul></div></div>`;

describe.skipIf(!BROWSER)("My Agents in a narrow agent pane at 200% zoom", () => {
    it("does not scroll sideways and keeps every long word inside the pane", async () => {
        cleanup();
        const { RpcApi } = await import("@/app/store/rpc-api");
        const now = Date.now();
        const narrowRows = [
            {
                instance_id: "na",
                instance_name: "specialist",
                definition_id: "def-na",
                preview: "word ".repeat(30),
                identity_name: "work@example.com",
                node_count: 40,
                seat: { role: "specialist", qualifier: "releases and design", lead: null, area: null },
            },
            {
                instance_id: "nb",
                instance_name: "Omarchy",
                definition_id: "def-nb",
                preview: "one line",
                identity_name: "No auth",
                node_count: 2,
            },
            {
                instance_id: "nc",
                instance_name: "Ada",
                definition_id: "def-nc",
                preview: "one line",
                identity_name: "No auth",
                node_count: 1,
                agent_type: "container",
            },
        ];
        vi.mocked(RpcApi.ListRecentSessionsCommand).mockResolvedValue({
            rows: narrowRows.map((r, i) => ({
                provider: "claude",
                definition_name: "Claude Code",
                working_directory: "/tmp",
                identity_id: "id",
                memory_id: "m",
                memory_name: "m",
                block_id_hint: "blk",
                last_active_at: now - 60_000 * (i + 1),
                has_snapshot: true,
                agent_created_at: now - 7_776_000_000,
                started_at: now - 3_600_000,
                ...r,
            })),
            degraded: [],
        } as never);
        // Each with its "stopped" chip, the badge that stands beside a name most often.
        const runtimeOf = () => ({ state: "stopped" }) as never;
        render(() => <MyAgentsList onReattach={() => {}} computerName={() => "Omarchy"} runtimeOf={runtimeOf} />);
        await screen.findAllByTestId("agent-my-agents-entry");
        const body = document.body.innerHTML;
        const css = [
            sass.compile(join(__dirname, "..", "styles", "_picker.scss")).css,
            sass.compile(join(__dirname, "..", "styles", "_recent-sessions.scss")).css,
            sass.compile(join(__dirname, "..", "styles", "_responsive.scss")).css,
            sass.compile(join(__dirname, "..", "..", "..", "element", "ui", "ui.scss")).css,
            sass.compile(join(__dirname, "..", "..", "..", "element", "ui", "tag.scss")).css,
            sass.compile(join(__dirname, "..", "..", "..", "element", "ui", "pill.scss")).css,
            sass.compile(join(__dirname, "RuntimeBadge.scss")).css,
        ].join("\n");
        // 360: wide enough here for a name's shortest form and its chip on one line, narrow enough to cut the name.
        const widths = [240, 300, 360];
        const panes = widths
            .map(
                (w) =>
                    `<div data-case="w${w}z2" style="width:${w}px"><div class="agent-pane" style="container-type:inline-size;container-name:agent-pane">` +
                    `<div class="agent-view" style="zoom:2"><div class="agent-picker">${body}${NARROW_COPY}</div></div></div></div>`
            )
            .join("");
        const MEASURE_NARROW = `
const out = {};
for (const p of document.querySelectorAll("[data-case]")) {
  const picker = p.querySelector(".agent-picker");
  const pane = p.getBoundingClientRect();
  const over = [...picker.querySelectorAll("*")].filter((el) => { const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0 && (r.right > pane.right + 0.5 || r.left < pane.left - 0.5); }).slice(0, 8).map((el) => ({ tag: el.tagName, cls: String(el.className), text: (el.textContent || "").slice(0, 30), left: el.getBoundingClientRect().left, right: el.getBoundingClientRect().right }));
  const visibleIcons = [...picker.querySelectorAll(".agent-recent-sessions-icon")].filter((el) => { const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; }).length;
  const entries = [...picker.querySelectorAll(".agent-recent-sessions-entry")].map((el) => ({
    name: el.textContent,
    width: el.getBoundingClientRect().width,
    minWidth: parseFloat(getComputedStyle(el).minWidth) || 0,
    lineWidth: el.closest(".agent-recent-sessions-line1").getBoundingClientRect().width,
  }));
  out[p.dataset.case] = { scrollWidth: picker.scrollWidth, clientWidth: picker.clientWidth, over, visibleIcons, entries };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;
        const html = `<!doctype html><meta charset="utf-8"><style>${NARROW_TOKENS}\n${css}</style>${panes}<script>window.addEventListener("load",()=>{${MEASURE_NARROW}})</script>`;
        const r = await measureInBrowser<
            Record<string, { scrollWidth: number; clientWidth: number; over: unknown[]; visibleIcons: number; entries: { name: string; width: number; minWidth: number; lineWidth: number }[] }>
        >(BROWSER!, html, {
            width: 800,
            height: 1600,
        });
        for (const w of widths) {
            const m = r[`w${w}z2`];
            expect(m.scrollWidth, `w${w}: ${JSON.stringify(m.over)}`).toBeLessThanOrEqual(m.clientWidth + 0.5);
            expect(m.over, `w${w}`).toEqual([]);
            expect(m.visibleIcons, `w${w}: the logo column is hidden`).toBe(0);
            const ada = m.entries.find((e) => e.name === "Ada");
            expect(ada, `w${w}: Ada's tile`).toBeTruthy();
            expect(ada!.minWidth, `w${w}: the name keeps its 7ch floor beside a badge`).toBeGreaterThan(0);
            expect(ada!.width, `w${w}: Ada's name is not a sliver`).toBeGreaterThanOrEqual(60);
            // A badge beside it cut "made-up-one" and "made-up-two" to the same "ma…".
            for (const e of m.entries) expect(e.width, `w${w}: ${e.name} has its line to itself`).toBeCloseTo(e.lineWidth, 0);
        }
        cleanup();
    }, 90_000);
});
