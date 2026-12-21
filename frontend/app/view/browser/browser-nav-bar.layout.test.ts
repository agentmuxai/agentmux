// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A thin browser toolbar puts the address bar on the first row and the control
 * buttons on the row below. Tab follows the nodes browser-nav-order.ts moves,
 * with reading-flow turned off, because the app's engine tabs in DOM order.
 * A wide bar stays one row and tabs Back first. Skips with no usable browser.
 */

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { connectPage, evaluate, startBrowser, waitForDrawnPage } from "@/app/view/agent/components/layout-browser-cdp";
import { findBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";
import { TOOLBAR_STACK_BELOW_PX, toolbarSlotOrder } from "./browser-nav-order";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css = sass.compile(join(__dirname, "browser-view.scss")).css;
const TOKENS = `:root{--space-1:4px;--space-2:8px;--text-sm:12px;--text-md:14px;--zoomfactor:1;
--border-color:#444;--main-bg-color:#111;--main-text-color:#eee;--form-element-bg-color:#1b1b1b;
--font-mono:ui-monospace,monospace;--highlight-bg-color:#333;--z-pane-overlay:5}
*{box-sizing:border-box}body{margin:0;background:#111;color:#eee}
.case{margin:0 0 24px;overflow:hidden}
.browser-nav-bar-grid{reading-flow:normal !important}`;

const SLOT_SELECTOR = {
    nav: ".browser-nav-group--nav",
    bookmarks: ".browser-nav-group--bookmarks",
    break: ".browser-nav-break",
    address: ".browser-address-wrap",
    profile: ".browser-nav-group--profile",
} as const;

/** The product moves these nodes (browser-nav-order.ts). reading-flow is forced off,
 *  so Tab follows that order the way the app's engine does. Run after layout:
 *  clientWidth is 0 until the page is drawn. */
const reorderSource = `(() => {
  const below = ${TOOLBAR_STACK_BELOW_PX};
  const order = ${JSON.stringify({
      stacked: toolbarSlotOrder(true).map((slot) => SLOT_SELECTOR[slot]),
      wide: toolbarSlotOrder(false).map((slot) => SLOT_SELECTOR[slot]),
  })};
  for (const bar of document.querySelectorAll(".browser-nav-bar")) {
    const grid = bar.querySelector(".browser-nav-bar-grid");
    const stacked = bar.clientWidth > 0 && bar.clientWidth < below;
    place(grid, stacked ? order.stacked : order.wide);
  }
  function place(grid, sels) {
    const nodes = sels.map((sel) => grid.querySelector(":scope > " + sel));
    if (nodes.some((node) => !node)) return;
    if (nodes.every((node, index) => grid.children[index] === node)) return;
    const active = document.activeElement;
    const anchor = nodes.find((node) => node === active || node.contains(active));
    if (!anchor) {
      for (const node of nodes) grid.appendChild(node);
      return;
    }
    const at = nodes.indexOf(anchor);
    for (const node of nodes.slice(0, at)) grid.insertBefore(node, anchor);
    let after = anchor.nextSibling;
    for (const node of nodes.slice(at + 1)) {
      if (node === after) { after = node.nextSibling; continue; }
      grid.insertBefore(node, after);
    }
  }
  const narrowGrid = document.querySelector("#narrow .browser-nav-bar-grid");
  const input = document.getElementById("narrow-address");
  place(narrowGrid, order.wide);
  place(narrowGrid, order.stacked);
})()`;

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
    width: number;
    order: string[];
    addressAbove: boolean;
    sameRow: boolean;
    bookmarksWithAddress: boolean;
    profileWithNav: boolean;
    controlsPast: boolean;
    addressShare: number;
    tabs: string[];
};

let rows: Record<"narrow" | "wide" | "mid" | "zoomed", Row>;
let typing: { blurred: string; focused: string; value: string; start: number; end: number; active: string };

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
            await evaluate(
                send,
                `(() => {
                  const input = document.getElementById("narrow-address");
                  input.value = "typed.example";
                  input.focus();
                  input.setSelectionRange(5, 9);
                  input.dataset.blurred = "0";
                  input.dataset.focused = "0";
                  input.addEventListener("blur", () => {
                    input.dataset.blurred = String(Number(input.dataset.blurred) + 1);
                    input.value = "https://page.example/";
                  });
                  input.addEventListener("focus", () => {
                    input.dataset.focused = String(Number(input.dataset.focused) + 1);
                    input.select();
                  });
                })()`
            );
            await evaluate(send, reorderSource);
            typing = await evaluate(send, `(() => {
              const input = document.getElementById("narrow-address");
              return { blurred: input.dataset.blurred, focused: input.dataset.focused, value: input.value, start: input.selectionStart, end: input.selectionEnd, active: document.activeElement.id };
            })()`);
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
                        width: bar.clientWidth,
                        order: [...grid.children].map((child) => child.className.split(" ").pop()),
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
        expect(rows.narrow.width).toBeLessThan(TOOLBAR_STACK_BELOW_PX);
        expect(rows.narrow.order).toEqual(["browser-address-wrap", "browser-nav-group--bookmarks", "browser-nav-break", "browser-nav-group--nav", "browser-nav-group--profile"]);
        expect(rows.narrow.addressAbove).toBe(true);
        expect(rows.narrow.sameRow).toBe(false);
        expect(rows.narrow.bookmarksWithAddress).toBe(true);
        expect(rows.narrow.profileWithNav).toBe(true);
        expect(rows.narrow.controlsPast).toBe(false);
        expect(rows.narrow.addressShare).toBeGreaterThan(0.5);
        expect(rows.narrow.tabs).toEqual(["narrow-address", "narrow-bookmarks", "narrow-back", "narrow-profile"]);
        expect(typing).toEqual({ blurred: "0", focused: "0", value: "typed.example", start: 5, end: 9, active: "narrow-address" });
    });

    it("keeps a wide pane on one row, with the DOM's tab order", () => {
        if (!BROWSER) return;
        for (const name of ["wide", "mid"] as const) {
            expect(rows[name].width).toBeGreaterThanOrEqual(TOOLBAR_STACK_BELOW_PX);
            expect(rows[name].order[0]).toBe("browser-nav-group--nav");
            expect(rows[name].sameRow).toBe(true);
            expect(rows[name].bookmarksWithAddress).toBe(true);
            expect(rows[name].profileWithNav).toBe(true);
            expect(rows[name].controlsPast).toBe(false);
            expect(rows[name].tabs).toEqual([`${name}-back`, `${name}-bookmarks`, `${name}-address`, `${name}-profile`]);
        }
    });

    it("wraps a 500px pane at 200% zoom, where the bar's own width is under the breakpoint", () => {
        if (!BROWSER) return;
        expect(rows.zoomed.width).toBeLessThan(TOOLBAR_STACK_BELOW_PX);
        expect(rows.zoomed.order[0]).toBe("browser-address-wrap");
        expect(rows.zoomed.addressAbove).toBe(true);
        expect(rows.zoomed.bookmarksWithAddress).toBe(true);
        expect(rows.zoomed.profileWithNav).toBe(true);
        expect(rows.zoomed.controlsPast).toBe(false);
        expect(rows.zoomed.tabs).toEqual(["zoomed-address", "zoomed-bookmarks", "zoomed-back", "zoomed-profile"]);
    });
});
