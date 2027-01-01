// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The remote pane's composer measured in a real browser (jsdom has no layout): text not sent, kept after driving stops
 * or the view ends, sits right under its "Not sent" line at the size a text box has. Skips with no usable browser.
 */

import { join } from "node:path";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import * as sass from "sass";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";
import { createRemoteDrive } from "./remote-pane-drive";
import { RemoteComposer } from "./RemoteComposer";

afterEach(() => cleanup());

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const ui = sass.compile(join(__dirname, "../../element/ui/ui.scss")).css;
const composer = sass.compile(join(__dirname, "styles/_remote-composer.scss")).css;
const TOKENS = `:root{--text-sm:12px;--space-1:4px;--space-2:8px;--space-3:12px;--ui-height:24px;--leading-normal:1.4;
--border-color:#ccc;--secondary-text-color:#555;--error-text-color:#c00}body{margin:0;font:13px sans-serif}`;

/** The composer's markup after the person typed while driving, and then `stop` happened. */
function markupAfter(stop: "stopped driving" | "ended"): string {
    const drive = createRemoteDrive({ computer: "c1", agent: "Posa" }, { send: async () => ({ status: "delivered" }) });
    drive.learn("allowed");
    const [ended, setEnded] = createSignal(false);
    const { container } = render(() => <RemoteComposer drive={drive} host={() => "Atrium"} agent={() => "Posa"} live={() => true} ended={ended} />);
    drive.start();
    fireEvent.input(screen.getByRole("textbox"), { target: { value: "run the tests again" } });
    if (stop === "ended") setEnded(true);
    else drive.stop();
    const html = container.innerHTML;
    cleanup();
    return html;
}

const MEASURE = `
const out = {};
for (const pane of document.querySelectorAll("[data-case]")) {
    const box = pane.querySelector("textarea").getBoundingClientRect();
    const hint = pane.querySelector("textarea").previousElementSibling.getBoundingClientRect();
    out[pane.dataset.case] = { gap: Math.round(box.top - hint.bottom), hint: Math.round(hint.height), box: Math.round(box.height) };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

type Sizes = { gap: number; hint: number; box: number };

describe.skipIf(!BROWSER)("RemoteComposer layout", () => {
    it("text not sent sits right under its line, after stopping and in an ended view", async () => {
        const panes = (["stopped driving", "ended"] as const)
            .map((stop) => `<div class="agent-view" data-case="${stop}" style="width:460px">${markupAfter(stop)}</div>`)
            .join("");
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}${ui}${composer}</style><body>${panes}<script>${MEASURE}</script></body>`;
        const sizes = await measureInBrowser<Record<string, Sizes>>(BROWSER!, html, { width: 500, height: 900 });
        for (const [stop, { gap, hint, box }] of Object.entries(sizes)) {
            expect(gap, `${stop}: space between the line and the box`).toBeLessThanOrEqual(10);
            expect(hint, `${stop}: the line's height`).toBeLessThanOrEqual(24);
            expect(box, `${stop}: the box's height`).toBeLessThanOrEqual(110);
        }
        expect(Object.keys(sizes)).toHaveLength(2);
    }, 90_000);
});
