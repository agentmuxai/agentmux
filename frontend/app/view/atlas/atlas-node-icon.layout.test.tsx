// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The two icons on an Atlas agent node, measured in a real browser: the harness and its model badge keep their sizes
 * and stay inside the node at the map's scales, the badge is legible at the smallest scale of a whole card
 * (atlas-layout.ts MIN_READABLE_K), the pair is cut from the name rather than pushing it out, and the badge's ring is the theme's own
 * background in light and dark. The fixture uses the real component's markup (AtlasAgentIcon) and the real atlas.scss;
 * it skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { cleanup, render } from "@solidjs/testing-library";
import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";
import { AtlasAgentIcon, MIN_BADGE_SCALE } from "./atlas-agent-icon";
import type { AtlasAgent } from "./atlas-graph";
import { NODE_H, NODE_W } from "./atlas-layout";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = [join(__dirname, "atlas.scss"), join(__dirname, "atlas-frames.scss"), join(__dirname, "../../element/ui/ui.scss")].map((f) => sass.compile(f).css).join("\n");

const darkTokens = `--main-text-color:#ddd;--secondary-text-color:#999;--accent-color:#58c142;--border-color:#333;--main-bg-color:#222;
--hover-bg-color:#2a2a2a;--error-text-color:#e55;--success-text-color:#5c5;--warning-text-color:#ec5;--highlight-bg-color:#333;
--font-sans:Arial,sans-serif;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--leading-tight:1.2;
--space-1:4px;--space-2:8px;--space-3:12px;--radius-sm:3px;--radius-full:999px;--duration-quick:0s;
--ui-height:28px;--ui-pad-x:12px;--ui-pad-y:4px;--ui-gap:6px;--ui-font-size:13px;--ui-icon-size:12px;--ui-font-weight:500`;
const lightTokens = `--main-text-color:#222;--secondary-text-color:#666;--accent-color:#3f8f2f;--border-color:#ccc;--main-bg-color:#fff;
--hover-bg-color:#f0f0f0;--error-text-color:#c33;--success-text-color:#3a3;--warning-text-color:#b80;--highlight-bg-color:#eee;
--font-sans:Arial,sans-serif;--text-2xs:10px;--text-xs:11px;--text-sm:12px;--text-base:13px;--leading-tight:1.2;
--space-1:4px;--space-2:8px;--space-3:12px;--radius-sm:3px;--radius-full:999px;--duration-quick:0s;
--ui-height:28px;--ui-pad-x:12px;--ui-pad-y:4px;--ui-gap:6px;--ui-font-size:13px;--ui-icon-size:12px;--ui-font-weight:500`;

const agent = (provider: string): AtlasAgent => ({
    key: `local/${provider}`,
    name: "Ann",
    provider,
    state: "working",
    line: null,
    machine: "local",
    agentId: "id-ann",
    seat: null,
    contextTokens: null,
    currentTool: null,
    blockId: null,
    runtimeId: null,
    remote: false,
    stale: false,
});

/** The real component's markup for a harness, as a node draws it. */
function iconHtml(provider: string): string {
    const { container } = render(() => <AtlasAgentIcon agent={agent(provider)} />);
    const html = container.firstElementChild!.outerHTML;
    cleanup();
    return html;
}

interface Case {
    id: string;
    name: string;
    state: string;
    provider: string;
}
const CASES: Case[] = [
    { id: "short", name: "Ann", state: "working", provider: "claude" },
    { id: "long", name: "An-agent-with-a-long-name", state: "needs you", provider: "codex" },
];

function nodeHtml(c: Case, left: number): string {
    return (
        `<div class="atlas-node atlas-node--working" id="${c.id}" style="left:${left}px;top:6px;width:${NODE_W}px;height:${NODE_H}px">` +
        `<span class="atlas-node__head"><span class="atlas-node__top">${iconHtml(c.provider)}` +
        `<span class="atlas-mark atlas-mark--working"></span><span class="atlas-node__name">${c.name}</span>` +
        `<span class="atlas-node__state">${c.state}</span></span>` +
        `<span class="atlas-node__sub">Working</span></span></div>`
    );
}

const THEMES: { name: string; tokens: string; bg: string }[] = [
    { name: "dark", tokens: darkTokens, bg: "rgb(34, 34, 34)" },
    { name: "light", tokens: lightTokens, bg: "rgb(255, 255, 255)" },
];
const SCALES = [MIN_BADGE_SCALE, 1, 1.5] as const;

function page(): string {
    const rows = THEMES.flatMap((theme) =>
        SCALES.map((scale) => {
            const id = `${theme.name}-${scale}`;
            const height = Math.ceil((NODE_H + 12) * scale) + 8;
            return (
                `<div class="pane" data-theme="${theme.name}" data-scale="${scale}" style="position:relative;width:720px;height:${height}px;margin-bottom:2px">` +
                `<div class="atlas-world" style="position:relative;transform:scale(${scale});transform-origin:0 0">` +
                CASES.map((c, i) => nodeHtml({ ...c, id: `${id}-${c.id}` }, 6 + i * 160)).join("") +
                `</div></div>`
            );
        })
    ).join("");
    // Each row carries its own theme's variables, so a light and a dark row share the page.
    const themed = THEMES.map((t) => `.pane[data-theme="${t.name}"]{${t.tokens}}`).join("\n");
    return (
        `<!doctype html><meta charset="utf-8"><style>${themed}\nbody{margin:0;background:#888}\n${css}</style>` +
        rows +
        `<script>window.addEventListener("load",()=>{${MEASURE}})</script>`
    );
}

const MEASURE = `
const out = {};
for (const node of document.querySelectorAll('.atlas-node')) {
  const scale = Number(node.closest('.pane').dataset.scale);
  const rect = node.getBoundingClientRect();
  const pair = node.querySelector('.dual-provider-logo').getBoundingClientRect();
  const badgeEl = node.querySelector('.dual-provider-logo-badge');
  const badge = badgeEl.getBoundingClientRect();
  const name = node.querySelector('.atlas-node__name');
  const nameRect = name.getBoundingClientRect();
  const stateEl = node.querySelector('.atlas-node__state');
  const state = stateEl.getBoundingClientRect();
  const words = document.createRange();
  words.selectNodeContents(stateEl);
  const word = words.getBoundingClientRect();
  const top = node.querySelector('.atlas-node__top').getBoundingClientRect();
  const head = node.querySelector('.atlas-node__head').getBoundingClientRect();
  out[node.id] = {
    scale,
    nodeW: rect.width, nodeH: rect.height,
    pairW: pair.width, pairH: pair.height,
    pairLeft: pair.left - rect.left, pairTop: pair.top - rect.top,
    pairRight: pair.right - rect.left, pairBottom: pair.bottom - rect.top,
    badgeW: badge.width, badgeH: badge.height,
    badgeLeft: badge.left - rect.left, badgeRight: badge.right - rect.left,
    badgeTop: badge.top - rect.top, badgeBottom: badge.bottom - rect.top,
    badgeBg: getComputedStyle(badgeEl).backgroundColor,
    nameLeft: nameRect.left - rect.left, nameRight: nameRect.right - rect.left,
    stateLeft: state.left - rect.left, stateRight: state.right - rect.left,
    wordWhole: word.left >= state.left - 0.5 && word.bottom <= state.bottom + 1,
    wordGone: word.top >= state.bottom - 1,
    nameCut: name.scrollWidth > name.clientWidth + 1,
    overflowX: node.scrollWidth - node.clientWidth,
    topTop: top.top - rect.top, topBottom: top.bottom - rect.top,
    topH: top.height, headH: head.height,
  };
}
const pre = document.createElement('pre'); pre.id = 'result'; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);`;

interface Measured {
    scale: number;
    nodeW: number;
    nodeH: number;
    pairW: number;
    pairH: number;
    pairLeft: number;
    pairTop: number;
    pairRight: number;
    pairBottom: number;
    badgeW: number;
    badgeH: number;
    badgeLeft: number;
    badgeRight: number;
    badgeTop: number;
    badgeBottom: number;
    badgeBg: string;
    nameLeft: number;
    nameRight: number;
    stateLeft: number;
    stateRight: number;
    wordWhole: boolean;
    wordGone: boolean;
    nameCut: boolean;
    overflowX: number;
    topTop: number;
    topBottom: number;
    topH: number;
    headH: number;
}

let measured: Record<string, Measured> = {};

describe.skipIf(!BROWSER)("Atlas agent node icon", () => {
    it("renders at each theme and map scale", async () => {
        measured = await measureInBrowser<Record<string, Measured>>(BROWSER!, page(), { width: 780, height: 420, timeoutMs: 60_000 });
    }, 90_000);

    const m = (theme: string, scale: number, c: Case) => measured[`${theme}-${scale}-${c.id}`];

    it("draws the harness and its maker's badge at every scale", () => {
        for (const theme of THEMES) {
            for (const scale of SCALES) {
                for (const c of CASES) {
                    const r = m(theme.name, scale, c);
                    expect(r, `${theme.name} ${scale} ${c.id}`).toBeTruthy();
                    expect(r.pairW, `${theme.name} ${scale} ${c.id} harness`).toBeCloseTo(16 * scale, 0);
                    expect(r.badgeW, `${theme.name} ${scale} ${c.id} badge`).toBeCloseTo(10 * scale, 0);
                }
            }
        }
    });

    it("keeps the badge legible at the smallest fitted scale, and both marks inside the node", () => {
        for (const theme of THEMES) {
            for (const scale of SCALES) {
                for (const c of CASES) {
                    const r = m(theme.name, scale, c);
                    const where = `${theme.name} ${scale} ${c.id}`;
                    // 16 px harness and 10 px badge at the map's scale; at the fitted floor that is 9.6 and 6 px.
                    expect(r.pairW, `${where} harness on screen`).toBeGreaterThanOrEqual(16 * MIN_BADGE_SCALE - 0.6);
                    expect(r.badgeW, `${where} badge on screen`).toBeGreaterThanOrEqual(10 * MIN_BADGE_SCALE - 0.4);
                    expect(r.pairLeft, `${where} pair left`).toBeGreaterThanOrEqual(-0.5);
                    expect(r.pairTop, `${where} pair top`).toBeGreaterThanOrEqual(-0.5);
                    expect(r.badgeRight, `${where} badge right`).toBeLessThanOrEqual(r.nodeW + 0.5);
                    expect(r.badgeBottom, `${where} badge bottom`).toBeLessThanOrEqual(r.nodeH + 0.5);
                }
            }
        }
    });

    it("cuts a long name from its end rather than pushing the state or the pair out of the node", () => {
        for (const theme of THEMES) {
            for (const scale of SCALES) {
                for (const c of CASES) {
                    const r = m(theme.name, scale, c);
                    const where = `${theme.name} ${scale} ${c.id}`;
                    expect(r.overflowX, `${where} sideways`).toBeLessThanOrEqual(1);
                    expect(r.nameRight, `${where} name end`).toBeLessThanOrEqual(r.stateLeft + 1);
                    expect(r.stateRight, `${where} state end`).toBeLessThanOrEqual(r.nodeW + 0.5);
                    if (c.id === "long" && scale <= 1) expect(r.nameCut, `${where} long name cut`).toBe(true);
                }
            }
        }
    });

    it("says the state's word whole, or not at all beside a name that leaves it no room", () => {
        for (const theme of THEMES) {
            for (const scale of SCALES) {
                expect(m(theme.name, scale, CASES[0]).wordWhole, `${theme.name} ${scale} short`).toBe(true);
                expect(m(theme.name, scale, CASES[1]).wordGone, `${theme.name} ${scale} long`).toBe(true);
            }
        }
    });

    it("rings the badge in the theme's own background, in light and dark", () => {
        for (const theme of THEMES) {
            for (const scale of SCALES) {
                for (const c of CASES) expect(m(theme.name, scale, c).badgeBg, `${theme.name} ${scale} ${c.id}`).toBe(theme.bg);
            }
        }
    });

    it("keeps the top line as tall as the node's two lines allow, with the icon inside it", () => {
        for (const theme of THEMES) {
            for (const scale of SCALES) {
                for (const c of CASES) {
                    const r = m(theme.name, scale, c);
                    const where = `${theme.name} ${scale} ${c.id}`;
                    expect(r.headH, `${where} head`).toBeCloseTo((NODE_H - 2) * scale, 0);
                    expect(r.topH, `${where} top line`).toBeGreaterThanOrEqual(Math.max(16, 10) * scale - 0.5);
                    expect(r.pairTop, `${where} icon top`).toBeGreaterThanOrEqual(r.topTop - 1);
                    expect(r.pairBottom, `${where} icon bottom`).toBeLessThanOrEqual(r.topBottom + 1);
                }
            }
        }
    });
});
