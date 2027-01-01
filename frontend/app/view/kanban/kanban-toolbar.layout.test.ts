// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = [join(__dirname, "kanban.scss"), join(__dirname, "../warden-shared/warden-manager-chrome.scss")]
    .map((file) => sass.compile(file).css)
    .join("\n");

const TOKENS = `:root{--main-text-color:#ddd;--secondary-text-color:#999;--main-bg-color:#222;--border-color:#333;--accent-color:#58c142;
--text-base:13px;--text-sm:12px;--space-1:4px;--space-2:8px;--space-3:12px;--ui-height:28px;--duration-quick:0s}
body{margin:0;background:#111;color:#ddd;font:13px Arial,sans-serif}
.warden-manager-body{box-sizing:border-box}
.kanban-toolbar__control{box-sizing:border-box;flex:0 0 auto;height:28px;padding:4px 8px;white-space:nowrap;background:#444}`;

const CASES = [
    { width: 800, height: 437 },
    { width: 400, height: 873 },
    { width: 300, height: 370 },
    { width: 1600, height: 1000 },
];

const SCROLL_CASE = { width: 300, height: 200 };

function pane(width: number, height: number): string {
    const controls = [140, 180, 220, 150, 130, 120, 110, 110, 100, 40, 40]
        .map((controlWidth) => `<div class="kanban-toolbar__control" style="width:${controlWidth}px">control</div>`)
        .join("");
    return (
        `<div class="warden-manager-body kanban" id="pane-${width}-${height}" style="width:${width}px;height:${height}px">` +
        `<div class="kanban-toolbar">${controls}</div>` +
        `<div class="kanban-strip" style="height:40px;flex:0 0 auto">agents</div>` +
        `<div class="kanban-board" style="height:600px"><div style="height:600px"></div></div>` +
        `</div>`
    );
}

interface Measured {
    toolbarHeight: number;
    toolbarContentHeight: number;
    nextTop: number;
    toolbarBottom: number;
    paneScrollHeight: number;
    paneClientHeight: number;
    paneOverflowY: string;
    boardHeight: number;
    boardTopAfterScroll: number;
    paneBottom: number;
}

let measured: Record<string, Measured> = {};

if (BROWSER) {
    beforeAll(async () => {
        const html = [...CASES, SCROLL_CASE].map((c) => pane(c.width, c.height)).join("");
        measured = await measureInBrowser<Record<string, Measured>>(
            BROWSER,
            `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${html}<script>
                window.addEventListener("load", () => {
                    const result = {};
                    for (const pane of document.querySelectorAll(".warden-manager-body")) {
                        const toolbar = pane.querySelector(".kanban-toolbar");
                        const next = toolbar.nextElementSibling;
                        const board = pane.querySelector(".kanban-board");
                        const toolbarRect = toolbar.getBoundingClientRect();
                        const nextRect = next.getBoundingClientRect();
                        const paneRect = pane.getBoundingClientRect();
                        pane.scrollTop = pane.scrollHeight;
                        result[pane.id] = {
                            toolbarHeight: toolbarRect.height,
                            toolbarContentHeight: toolbar.scrollHeight,
                            nextTop: nextRect.top,
                            toolbarBottom: toolbarRect.bottom,
                            paneScrollHeight: pane.scrollHeight,
                            paneClientHeight: pane.clientHeight,
                            paneOverflowY: getComputedStyle(pane).overflowY,
                            boardHeight: board.getBoundingClientRect().height,
                            boardTopAfterScroll: board.getBoundingClientRect().top,
                            paneBottom: paneRect.bottom,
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
                result.toolbarBottom - 1
            );
        }
    });

    it("lets a short pane scroll the board into view", () => {
        const result = measured[`pane-${SCROLL_CASE.width}-${SCROLL_CASE.height}`];
        expect(result.paneOverflowY, "short pane exposes its vertical scroll").toMatch(/auto|scroll/);
        expect(result.boardHeight, "short pane keeps a useful board height").toBeGreaterThanOrEqual(192 - 1);
        expect(result.paneScrollHeight, "short pane has scrollable content").toBeGreaterThan(result.paneClientHeight);
        expect(result.boardTopAfterScroll, "board is reachable after scrolling").toBeLessThan(result.paneBottom);
    });
});
