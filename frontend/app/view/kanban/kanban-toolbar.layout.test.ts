// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = [
    join(__dirname, "../warden-shared/warden-manager-chrome.scss"),
    join(__dirname, "kanban.scss"),
    join(__dirname, "kanban-epics.scss"),
]
    .map((file) => sass.compile(file).css)
    .join("\n");

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--main-bg-color:#222;--border-color:#333;--accent-color:#58c142;
--text-base:13px;--text-sm:12px;--space-1:4px;--space-2:8px;--space-3:12px;--ui-height:28px;--duration-quick:0s}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}
.warden-manager-body{box-sizing:border-box}
.kanban-container{position:relative;isolation:isolate}
.ui-side-panel{position:absolute;top:0;right:0;bottom:0;width:100px}
.kanban-toolbar__control{box-sizing:border-box;flex:0 0 auto;height:28px;padding:4px 8px;white-space:nowrap;background:#444}`;

const CASES = [
    { width: 800, height: 437 },
    { width: 400, height: 873 },
    { width: 300, height: 370 },
    { width: 1600, height: 1000 },
];

const SCROLL_CASE = { width: 300, height: 200 };
const EPICS_CASE = { width: 300, height: 200 };
const LANES_CASE = { width: 300, height: 200 };

function pane(width: number, height: number): string {
    const controls = [140, 180, 220, 150, 130, 120, 110, 110, 100, 40, 40]
        .map((controlWidth) => `<div class="kanban-toolbar__control" style="width:${controlWidth}px">control</div>`)
        .join("");
    return (
        `<div class="kanban-container" id="container-${width}-${height}" style="width:${width}px;height:${height}px">` +
        `<div class="warden-manager-body kanban" id="pane-${width}-${height}" style="width:${width}px;height:${height}px">` +
        `<div class="kanban-toolbar">${controls}</div>` +
        `<div class="kanban-strip" style="height:40px;flex:0 0 auto">agents</div>` +
        `<div class="kanban-board" style="height:600px"><div style="height:600px"></div></div>` +
        `</div><div class="ui-side-panel" id="drawer-${width}-${height}"></div></div>`
    );
}

function epicsPane(width: number, height: number): string {
    return (
        `<div class="kanban-container" id="epics-container-${width}-${height}" style="width:${width}px;height:${height}px">` +
        `<div class="warden-manager-body kanban" id="epics-pane-${width}-${height}" style="width:${width}px;height:${height}px">` +
        `<div class="kanban-toolbar"><div class="kanban-toolbar__control" style="width:220px">control</div></div>` +
        `<div class="kanban-epics"><div style="height:600px">epics</div></div>` +
        `</div></div>`
    );
}

function lanesPane(width: number, height: number): string {
    return (
        `<div class="kanban-container" id="lanes-container-${width}-${height}" style="width:${width}px;height:${height}px">` +
        `<div class="warden-manager-body kanban" id="lanes-pane-${width}-${height}" style="width:${width}px;height:${height}px">` +
        `<div class="kanban-toolbar"><div class="kanban-toolbar__control" style="width:220px">control</div></div>` +
        `<div class="kanban-lanes"><div class="kanban-board"><div style="height:40px">lane</div></div></div>` +
        `</div></div>`
    );
}

interface Measured {
    toolbarHeight: number;
    toolbarContentHeight: number;
    nextTop: number;
    lastControlBottom: number;
    paneScrollHeight: number;
    paneClientHeight: number;
    paneOverflowY: string;
    boardHeight: number;
    boardTopAfterScroll: number;
    paneBottom: number;
    drawerTopAfterScroll: number;
    containerTop: number;
    epicsHeight: number;
    lanesHeight: number;
}

let measured: Record<string, Measured> = {};

if (BROWSER) {
    beforeAll(async () => {
        const html =
            [...CASES, SCROLL_CASE].map((c) => pane(c.width, c.height)).join("") +
            epicsPane(EPICS_CASE.width, EPICS_CASE.height) +
            lanesPane(LANES_CASE.width, LANES_CASE.height);
        measured = await measureInBrowser<Record<string, Measured>>(
            BROWSER,
            `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${html}<script>
                window.addEventListener("load", () => {
                    const result = {};
                    for (const pane of document.querySelectorAll(".warden-manager-body")) {
                        const toolbar = pane.querySelector(".kanban-toolbar");
                        const next = toolbar.nextElementSibling;
                        const lastControl = toolbar.lastElementChild;
                        const board = pane.querySelector(".kanban-board");
                        const container = pane.parentElement;
                        const drawer = container.querySelector(".ui-side-panel");
                        const epics = pane.querySelector(".kanban-epics");
                        const lanes = pane.querySelector(".kanban-lanes");
                        const toolbarRect = toolbar.getBoundingClientRect();
                        const nextRect = next.getBoundingClientRect();
                        const lastControlRect = lastControl.getBoundingClientRect();
                        const paneRect = pane.getBoundingClientRect();
                        const containerRect = container.getBoundingClientRect();
                        pane.scrollTop = pane.scrollHeight;
                        result[pane.id] = {
                            toolbarHeight: toolbarRect.height,
                            toolbarContentHeight: toolbar.scrollHeight,
                            nextTop: nextRect.top,
                            lastControlBottom: lastControlRect.bottom,
                            paneScrollHeight: pane.scrollHeight,
                            paneClientHeight: pane.clientHeight,
                            paneOverflowY: getComputedStyle(pane).overflowY,
                            boardHeight: board?.getBoundingClientRect().height ?? 0,
                            boardTopAfterScroll: board?.getBoundingClientRect().top ?? 0,
                            paneBottom: paneRect.bottom,
                            drawerTopAfterScroll: drawer?.getBoundingClientRect().top ?? 0,
                            containerTop: containerRect.top,
                            epicsHeight: epics?.getBoundingClientRect().height ?? 0,
                            lanesHeight: lanes?.getBoundingClientRect().height ?? 0,
                        };
                    }
                    const output = document.createElement("pre");
                    output.id = "result";
                    output.textContent = JSON.stringify(result);
                    document.body.appendChild(output);
                });
            </script>`,
            { width: 1800, height: 1200 }
        );
    }, 90_000);
}

describe.skipIf(!BROWSER)("Kanban toolbar", () => {
    it("keeps every wrapped row above the following content", () => {
        for (const c of CASES) {
            const result = measured[`pane-${c.width}-${c.height}`];
            expect(result.toolbarHeight, `toolbar height at ${c.width}x${c.height}`).toBeGreaterThanOrEqual(
                result.toolbarContentHeight - 1
            );
            expect(result.nextTop, `following row at ${c.width}x${c.height}`).toBeGreaterThanOrEqual(
                result.lastControlBottom - 1
            );
        }
    });

    it("lets a short pane scroll the board into view", () => {
        const result = measured[`pane-${SCROLL_CASE.width}-${SCROLL_CASE.height}`];
        expect(result.paneOverflowY, "short pane exposes its vertical scroll").toMatch(/auto|scroll/);
        expect(result.boardHeight, "short pane keeps a useful board height").toBeGreaterThanOrEqual(192 - 1);
        expect(result.paneScrollHeight, "short pane has scrollable content").toBeGreaterThan(result.paneClientHeight);
        expect(result.boardTopAfterScroll, "board is reachable after scrolling").toBeLessThan(result.paneBottom);
        expect(result.drawerTopAfterScroll, "drawer stays at the visible pane top").toBeCloseTo(result.containerTop, 0);
    });

    it("keeps the Epics list usable in a short pane", () => {
        const result = measured[`epics-pane-${EPICS_CASE.width}-${EPICS_CASE.height}`];
        expect(result.epicsHeight, "short Epics pane keeps a useful list height").toBeGreaterThanOrEqual(192 - 1);
    });

    it("keeps the Lanes list usable in a short pane", () => {
        const result = measured[`lanes-pane-${LANES_CASE.width}-${LANES_CASE.height}`];
        expect(result.lanesHeight, "short Lanes pane keeps a useful list height").toBeGreaterThanOrEqual(192 - 1);
    });
});
