// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A thin browser toolbar puts the address bar on the first row and the control
 * buttons on the row below, and Tab follows that. A wide bar stays one row, and
 * its Tab order stays the DOM order. Skips with no usable browser.
 */

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { connectPage, evaluate, startBrowser, waitForDrawnPage } from "@/app/view/agent/components/layout-browser-cdp";
import { findBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "browser-view.scss")).css;
const TOKENS = `:root{--space-1:4px;--space-2:8px;--text-sm:12px;--text-md:14px;--zoomfactor:1;
--border-color:#444;--main-bg-color:#111;--main-text-color:#eee;--form-element-bg-color:#1b1b1b;
--font-mono:ui-monospace,monospace;--highlight-bg-color:#333;--z-pane-overlay:5}
*{box-sizing:border-box}body{margin:0;background:#111;color:#eee}
.case{margin:0 0 24px;overflow:hidden}`;

const bar = (name: string, width: number, zoom: number) =>
    `<div class="case" id="${name}" style="width:${width}px;--zoomfactor:${zoom}">` +
    `<button id="${name}-start">start</button>` +
    `<div class="browser-nav-bar"><div class="browser-nav-bar-grid">` +
    `<div class="browser-nav-group browser-nav-group--nav"><button id="${name}-back" class="browser-nav-btn">Back</button></div>` +
    `<div class="browser-nav-group browser-nav-group--bookmarks"><button id="${name}-bookmarks" class="browser-nav-btn">Bookmarks</button></div>` +
    `<div class="browser-nav-break" aria-hidden="true"></div>` +
    `<div class="browser-address-wrap"><input id="${name}-address" class="browser-address-bar"></div>` +
    `<div class="browser-nav-group browser-nav-group--profile"><button id="${name}-profile" class="browser-nav-btn">Profile</button></div>` +
    `</div></div></div>`;

type Row = {
    readingFlow: string;
    addressAbove: boolean;
    sameRow: boolean;
    bookmarksWithAddress: boolean;
    profileWithNav: boolean;
    controlsPast: boolean;
    addressShare: number;
    tabs: string[];
};

let rows: Record<"narrow" | "wide" | "mid" | "zoomed", Row>;

beforeAll(async () => {
    if (!BROWSER) return;
    const html =
        `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>` +
        bar("narrow", 360, 1) +
        bar("wide", 800, 1) +
        bar("mid", 500, 1) +
        bar("zoomed", 500, 2);
    const dir = mkdtempSync(join(tmpdir(), "agentmux-nav-"));
    const file = join(dir, "fixture.html");
    writeFileSync(file, html);
    const handle = startBrowser(BROWSER, file, join(dir, "run"), { width: 1400, height: 900 }, 20_000);
    const child = handle.child;
    try {
        const { send, close } = await connectPage(await handle.port);
        try {
            await waitForDrawnPage(send);
            const pressTab = async () => {
                const ev = { key: "Tab", code: "Tab", windowsVirtualKeyCode: 9, nativeVirtualKeyCode: 9, modifiers: 0 };
                await send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...ev });
                await send("Input.dispatchKeyEvent", { type: "keyUp", ...ev });
            };
            rows = {} as typeof rows;
            for (const name of ["narrow", "wide", "mid", "zoomed"] as const) {
                await evaluate(send, `document.getElementById("${name}-start").focus()`);
                const tabs: string[] = [];
                for (let i = 0; i < 4; i++) {
                    await pressTab();
                    tabs.push(await evaluate<string>(send, "document.activeElement.id"));
                }
                const box = await evaluate<Omit<Row, "tabs">>(
                    send,
                    `(() => {
                      const root = document.getElementById("${name}");
                      const bar = root.querySelector(".browser-nav-bar");
                      const grid = root.querySelector(".browser-nav-bar-grid");
                      const r = (sel) => root.querySelector(sel).getBoundingClientRect();
                      const address = r(".browser-address-bar");
                      const nav = r(".browser-nav-group--nav");
                      const bookmarks = r(".browser-nav-group--bookmarks");
                      const profile = r(".browser-nav-group--profile");
                      const barBox = bar.getBoundingClientRect();
                      const past = [address, bookmarks, nav, profile].some((box) => box.right > barBox.right + 1 || box.left < barBox.left - 1);
                      return {
                        readingFlow: getComputedStyle(grid).readingFlow || "",
                        addressAbove: address.bottom <= nav.top + 1,
                        sameRow: Math.abs(address.top - nav.top) < 8,
                        bookmarksWithAddress: Math.abs(bookmarks.top - address.top) < 8,
                        profileWithNav: Math.abs(profile.top - nav.top) < 8,
                        controlsPast: past,
                        addressShare: address.width / barBox.width
                      };
                    })()`
                );
                rows[name] = { ...box, tabs };
            }
        } finally {
            close();
        }
    } finally {
        if (child.exitCode === null) child.kill("SIGKILL");
        try {
            rmSync(dir, { recursive: true, force: true });
        } catch {
            // the profile can still be locked for a moment on Windows
        }
    }
}, 90_000);

describe("the browser toolbar when it wraps", () => {
    it("puts the address bar above the buttons in a thin pane, and Tab starts there", () => {
        if (!BROWSER) return;
        expect(rows.narrow.readingFlow).toBe("grid-rows");
        expect(rows.narrow.addressAbove).toBe(true);
        expect(rows.narrow.sameRow).toBe(false);
        expect(rows.narrow.bookmarksWithAddress).toBe(true);
        expect(rows.narrow.profileWithNav).toBe(true);
        expect(rows.narrow.controlsPast).toBe(false);
        expect(rows.narrow.addressShare).toBeGreaterThan(0.5);
        expect(rows.narrow.tabs).toEqual(["narrow-address", "narrow-bookmarks", "narrow-back", "narrow-profile"]);
    });

    it("keeps a wide pane on one row, with the DOM's tab order", () => {
        if (!BROWSER) return;
        for (const name of ["wide", "mid"] as const) {
            expect(rows[name].readingFlow).not.toBe("grid-rows");
            expect(rows[name].sameRow).toBe(true);
            expect(rows[name].bookmarksWithAddress).toBe(true);
            expect(rows[name].profileWithNav).toBe(true);
            expect(rows[name].controlsPast).toBe(false);
            expect(rows[name].tabs).toEqual([`${name}-back`, `${name}-bookmarks`, `${name}-address`, `${name}-profile`]);
        }
    });

    it("wraps a 500px pane at 200% zoom, where the bar's own width is under the breakpoint", () => {
        if (!BROWSER) return;
        expect(rows.zoomed.readingFlow).toBe("grid-rows");
        expect(rows.zoomed.addressAbove).toBe(true);
        expect(rows.zoomed.bookmarksWithAddress).toBe(true);
        expect(rows.zoomed.profileWithNav).toBe(true);
        expect(rows.zoomed.controlsPast).toBe(false);
        expect(rows.zoomed.tabs).toEqual(["zoomed-address", "zoomed-bookmarks", "zoomed-back", "zoomed-profile"]);
    });
});
