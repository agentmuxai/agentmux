// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The browser pane's HTTP sign-in card, measured in a real browser. A long callback used to size the card, so the
 * card and the address ran past the pane. The card stays inside a narrow pane and a zoomed one, and the address, the
 * realm and an error line wrap. The address is made up. Skips with no usable browser.
 */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const compile = (rel: string) => sass.compile(join(__dirname, rel)).css;
const CSS = [compile("../../../element/modal.scss"), compile("./BrowserAuthModal.scss")].join("\n");

const TOKENS = `:root{--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;--space-5:20px;--space-6:24px;
--text-sm:12px;--text-md:14px;--text-xl:20px;--zoomfactor:1;--border-color:#444;--tint-1:#1b1b1b;--main-bg-color:#111;
--main-text-color:#eee;--secondary-text-color:#aaa;--modal-bg-color:#222;--accent-color:#6af;--radius-lg:6px;
--font-weight-bold:700;--leading-tight:1.2;--leading-normal:1.4;--shadow-modal:none;--z-modal:100;
--duration-quick:0s;--ease-emphasized:linear;--ease-out:linear}
*{box-sizing:border-box}body{margin:0;font:13px/1.4 sans-serif;background:#111;color:#eee}button{font:inherit;white-space:nowrap}`;

// A made-up callback. No staging host and no real code.
const ADDRESS = "https://sign-in.example.test/oauth/callback?code=made-up&state=" + "a".repeat(160);
const REALM = "ExampleRealm" + "b".repeat(48);
const ERROR = "CouldNotCompleteSignIn" + "c".repeat(48);

/** A pane `w` × `h` with the sign-in card over it, at zoom `z`. */
const card = (name: string, z: number, w: number, h: number) =>
    `<div data-case="${name}" style="position:relative;width:${w}px;height:${h}px;--zoomfactor:${z};overflow:hidden">` +
    `<div class="modal-layer-mount"><div class="modal-root" data-scope="pane" data-placement="center">` +
    `<div class="modal-backdrop"></div>` +
    `<div class="modal-panel modal-panel--browser-auth" data-size="fit"><div class="modal-layer-content">` +
    `<header class="modal-panel-header"><h2 class="modal-panel-title">Authentication required</h2>` +
    `<p class="modal-panel-description"><strong class="browser-auth-modal-address" data-address>${ADDRESS}</strong> ` +
    `says: <em class="browser-auth-modal-realm" data-realm>${REALM}</em></p></header>` +
    `<div class="modal-panel-body browser-auth-modal-body">` +
    `<label class="browser-auth-modal-field"><span>Username</span><input class="browser-auth-modal-input" data-input></label>` +
    `<label class="browser-auth-modal-field"><span>Password</span><input class="browser-auth-modal-input" type="password"></label>` +
    `<label class="browser-auth-modal-save-field"><input type="checkbox"><span>Save this credential</span></label>` +
    `<p data-error>${ERROR}</p></div>` +
    `<footer class="modal-panel-footer"><button data-btn type="button">Cancel</button>` +
    `<button data-btn type="button">Sign in</button></footer>` +
    `</div></div></div></div></div>`;

const MEASURE = `
const out = {};
const num = (n) => Math.round(n * 10) / 10;
const boxInside = (a, b) => a.left >= b.left - 1 && a.right <= b.right + 1 && a.top >= b.top - 1 && a.bottom <= b.bottom + 1;
const across = (el, bound) => {
    const rects = [...el.getClientRects()];
    return { lines: rects.length, past: rects.some((r) => r.right > bound.right + 1 || r.left < bound.left - 1) };
};
for (const el of document.querySelectorAll("[data-case]")) {
    const panel = el.querySelector(".modal-panel");
    const pane = el.getBoundingClientRect();
    const pr = panel.getBoundingClientRect();
    const body = panel.querySelector(".browser-auth-modal-body");
    const input = panel.querySelector("[data-input]");
    const zoom = pr.width / panel.offsetWidth || 1;
    const pad = (parseFloat(getComputedStyle(body).paddingLeft) + parseFloat(getComputedStyle(body).paddingRight)) * zoom;
    const buttons = [...panel.querySelectorAll("[data-btn]")];
    const address = across(panel.querySelector("[data-address]"), pr);
    const realm = across(panel.querySelector("[data-realm]"), pr);
    const error = across(panel.querySelector("[data-error]"), pr);
    const buttonsAcross = buttons.every((b) => {
        const r = b.getBoundingClientRect();
        return r.left >= pr.left - 1 && r.right <= pr.right + 1;
    });
    const buttonsInView = buttons.every((b) => boxInside(b.getBoundingClientRect(), pr));
    panel.scrollTop = panel.scrollHeight;
    const buttonsReachable = buttons.every((b) => boxInside(b.getBoundingClientRect(), panel.getBoundingClientRect()));
    panel.scrollTop = 0;
    out[el.dataset.case] = {
        panelInside: boxInside(pr, pane),
        panelW: num(pr.width),
        panelH: num(pr.height),
        offsetW: panel.offsetWidth,
        overflowWrap: getComputedStyle(panel.querySelector("[data-address]")).overflowWrap,
        realmWrap: getComputedStyle(panel.querySelector("[data-realm]")).overflowWrap,
        errorWrap: getComputedStyle(panel.querySelector("[data-error]")).overflowWrap,
        addressLines: address.lines,
        addressPast: address.past,
        realmLines: realm.lines,
        realmPast: realm.past,
        errorPast: error.past,
        buttonsAcross,
        buttonsInView,
        buttonsReachable,
        inputFills: Math.abs(input.getBoundingClientRect().width - (body.getBoundingClientRect().width - pad)) <= 2,
        overflowY: getComputedStyle(panel).overflowY,
        scrollable: panel.scrollHeight > panel.clientHeight + 1,
        scrollX: panel.scrollWidth > panel.clientWidth + 1,
    };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

interface Measured {
    panelInside: boolean;
    panelW: number;
    panelH: number;
    offsetW: number;
    overflowWrap: string;
    realmWrap: string;
    errorWrap: string;
    addressLines: number;
    addressPast: boolean;
    realmLines: number;
    realmPast: boolean;
    errorPast: boolean;
    buttonsAcross: boolean;
    buttonsInView: boolean;
    buttonsReachable: boolean;
    inputFills: boolean;
    overflowY: string;
    scrollable: boolean;
    scrollX: boolean;
}

describe.skipIf(!BROWSER)("browser HTTP sign-in card", () => {
    it("stays inside the pane and wraps a long address, at 100% and 200%", async () => {
        const html =
            `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${CSS}</style>` +
            card("wide", 1, 800, 640) +
            card("mid", 1, 520, 760) +
            card("narrow", 1, 360, 640) +
            card("zoomed", 2, 360, 720) +
            card("zoomWide", 2, 720, 640) +
            card("zoomRoomy", 2, 1400, 640) +
            card("short", 1, 360, 180) +
            card("shortZoom", 2, 360, 220) +
            `<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<Record<string, Measured>>(BROWSER!, html, { width: 1500, height: 900 });

        for (const k of ["wide", "mid", "narrow", "zoomed", "zoomWide", "zoomRoomy", "short", "shortZoom"]) {
            const m = r[k];
            expect(m.panelInside, k).toBe(true);
            expect(m.overflowWrap, k).toBe("anywhere");
            expect(m.realmWrap, k).toBe("anywhere");
            expect(m.errorWrap, k).toBe("anywhere");
            expect(m.addressPast, k).toBe(false);
            expect(m.realmPast, k).toBe(false);
            expect(m.errorPast, k).toBe(false);
            expect(m.scrollX, k).toBe(false);
            expect(m.overflowY, k).toBe("auto");
            expect(m.buttonsAcross, k).toBe(true);
            expect(m.buttonsReachable, k).toBe(true);
            expect(m.inputFills, k).toBe(true);
        }
        // Above the compact threshold the card used to grow with the address.
        for (const k of ["wide", "mid"]) {
            expect(r[k].offsetW, k).toBeLessThanOrEqual(480);
            expect(r[k].addressLines, k).toBeGreaterThan(1);
            expect(r[k].buttonsInView, k).toBe(true);
        }
        // A wide pane at 200% still caps the card, in the panel's own pixels, and wraps the address.
        expect(r.zoomRoomy.offsetW).toBeLessThanOrEqual(480);
        expect(r.zoomRoomy.panelW).toBeLessThanOrEqual(1400);
        expect(r.zoomRoomy.addressLines).toBeGreaterThan(1);
        // A 360px pane, including compact mode, still wraps the address and the realm.
        expect(r.narrow.addressLines).toBeGreaterThan(1);
        expect(r.narrow.realmLines).toBeGreaterThan(1);
        expect(r.narrow.buttonsInView).toBe(true);
        // 200%: the painted card is inside the pane, and the address still wraps.
        expect(r.zoomed.addressLines).toBeGreaterThan(1);
        expect(r.zoomed.panelW).toBeLessThanOrEqual(360);
        expect(r.zoomWide.panelW).toBeLessThanOrEqual(720);
        expect(r.zoomWide.addressLines).toBeGreaterThan(1);
        // A short pane scrolls the card inside itself instead of painting past the pane.
        expect(r.short.scrollable).toBe(true);
        expect(r.short.panelH).toBeLessThanOrEqual(180);
        expect(r.shortZoom.panelH).toBeLessThanOrEqual(220);
    }, 60_000);
});
