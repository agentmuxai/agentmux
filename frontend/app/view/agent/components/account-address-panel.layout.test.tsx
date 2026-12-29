// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The address panel's layout, measured in a real browser: the box sits beside its heading at any pane width, an error
 * sits under the box, and the buttons stay level with the box. The markup is what the component renders. Skips with no
 * usable browser.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { join } from "node:path";
import * as sass from "sass";
import { afterEach, describe, expect, it } from "vitest";

import { AccountAddressPanel } from "./account-address-panel";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "./layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const css = ["../../../element/ui/ui.scss", "../styles/_composer-strip.scss"]
    .map((f) => sass.compile(join(__dirname, f)).css)
    .join("\n");
const TOKENS = `:root{--space-0-5:2px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;--text-xs:11px;--text-sm:12px;
--ui-height:28px;--ui-pad-x:12px;--ui-pad-y:4px;--ui-gap:6px;--ui-font-size:13px;--ui-icon-size:12px;--leading-tight:1.2}
body{margin:0;font:13px sans-serif}`;

const WIDTHS = [260, 400, 900];

const MEASURE = `
const out = {};
for (const pane of document.querySelectorAll("[data-pane]")) {
  const box = (sel) => { const el = pane.querySelector(sel); if (!el) return null; const r = el.getBoundingClientRect();
    return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, middle: (r.top + r.bottom) / 2 }; };
  out[pane.dataset.pane] = { pane: pane.getBoundingClientRect().right, label: box(".ui-field-label"), input: box("input"),
    error: box(".ui-field-error"), save: box('button[type="submit"]'), close: box(".ui-close"), other: box('button[type="button"]:not(.ui-close):not(.ui-field-info)') };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

interface Box {
    left: number;
    right: number;
    top: number;
    bottom: number;
    middle: number;
}
interface Seen {
    pane: number;
    label: Box;
    input: Box;
    error: Box | null;
    save: Box;
    close: Box;
    /** "Switch account". */
    other: Box;
}

/** The panel's markup, at rest or with the error an address that is not one gets. */
function markup(withError: boolean): string {
    const { container } = render(() => <AccountAddressPanel value="" onSave={async () => {}} onClose={() => {}} onSwitchAccount={() => {}} />);
    if (withError) {
        fireEvent.input(container.querySelector("input")!, { target: { value: "not an address" } });
        fireEvent.submit(container.querySelector("form")!);
    }
    const html = container.innerHTML;
    cleanup();
    return html;
}

async function measure(withError: boolean): Promise<Record<string, Seen>> {
    const panel = markup(withError);
    const body = WIDTHS.map((w) => `<div data-pane="${w}" style="width:${w}px;margin-bottom:8px">${panel}</div>`).join("");
    const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}\n${css}</style>${body}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
    return measureInBrowser<Record<string, Seen>>(BROWSER!, html, { width: 1200, height: 500 });
}

describe.skipIf(!BROWSER)("the address panel's layout", () => {
    afterEach(cleanup);

    it("keeps the box beside its heading and the buttons level with it, however wide the pane", async () => {
        const seen = await measure(false);
        for (const w of WIDTHS) {
            const m = seen[String(w)];
            const gap = m.input.left - m.label.right;
            expect(gap, `${w} px: the box starts after the heading`).toBeGreaterThanOrEqual(0);
            expect(gap, `${w} px: and right beside it`).toBeLessThanOrEqual(24);
            expect(m.close.right, `${w} px: nothing leaves the pane`).toBeLessThanOrEqual(m.pane + 0.5);
        }
        const wide = seen["900"];
        expect(wide.save.middle, "Save is level with the box").toBeCloseTo(wide.input.middle, 0);
        expect(wide.close.middle, "the close button too").toBeCloseTo(wide.input.middle, 0);
        expect(wide.other.middle, "and Switch account").toBeCloseTo(wide.input.middle, 0);
    }, 60_000);

    it("puts an error under the box, and leaves the buttons where they were", async () => {
        const seen = await measure(true);
        for (const w of WIDTHS) {
            const m = seen[String(w)];
            expect(m.error, `${w} px: the error shows`).not.toBeNull();
            expect(m.error!.left, `${w} px: under the box`).toBeCloseTo(m.input.left, 0);
            expect(m.error!.top, `${w} px: below it`).toBeGreaterThanOrEqual(m.input.bottom - 0.5);
        }
        const wide = seen["900"];
        expect(wide.save.middle, "Save stays level with the box").toBeCloseTo(wide.input.middle, 0);
    }, 60_000);
});
