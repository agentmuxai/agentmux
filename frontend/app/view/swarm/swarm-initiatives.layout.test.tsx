// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The initiatives panel in a narrow pane, measured in a real browser: nothing of it runs off the pane, and nothing to press
 * or read is cut. The narrowest width here is a 200 px pane zoomed to 150%. It renders the real panel, takes its markup in
 * the three states a card shows, and lays that out under the app's own styles. It skips, rather than fails, on a machine
 * with no usable browser (layout-browser.ts findBrowser).
 */

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const rpc = vi.hoisted(() => ({ list: vi.fn(), save: vi.fn() }));
vi.mock("@/app/store/rpc-api", async (original) => {
    const real = await original<typeof import("@/app/store/rpc-api")>();
    return { ...real, RpcApi: { ...real.RpcApi, SupervisorInitiativesCommand: rpc.list, SupervisorSaveInitiativeCommand: rpc.save } };
});

import { InitiativesPanel } from "./swarm-initiatives";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const APP = join(__dirname, "../..");
const UI = join(APP, "element/ui");
const styles = () =>
    [join(APP, "theme.scss"), join(UI, "ui.scss"), join(UI, "close-button.scss"), join(UI, "prompt-frame.scss"), join(UI, "confirm-panel.scss"), join(__dirname, "swarm-view.scss")]
        .map((f) => sass.compile(f).css)
        .join("\n");

const WIDTHS = [133, 200, 300, 440];
const STATES = ["list", "editor", "ending"] as const;

const NAME = "Keep the release notes and the upgrade checks in step with each other";

const MEASURE = `
const result = {};
for (const tree of document.querySelectorAll('.swarm-tree')) {
  const edge = tree.getBoundingClientRect().right;
  const seen = [...tree.querySelectorAll('.swarm-initiatives *')].filter((el) => el.getBoundingClientRect().width > 0);
  const named = (el) => (el.getAttribute('class') || el.tagName) + ' ' + (el.textContent || '').trim().slice(0, 30);
  const date = tree.querySelector('input[type=date]');
  let dateShort = 0;
  if (date) {
    const free = date.cloneNode(true);
    free.style.cssText = 'position:absolute;width:max-content;visibility:hidden';
    tree.appendChild(free);
    dateShort = Math.max(0, Math.round(free.getBoundingClientRect().width - date.getBoundingClientRect().width));
    free.remove();
  }
  result[tree.id] = {
    buttons: seen.filter((el) => el.tagName === 'BUTTON').length,
    past: seen.filter((el) => el.getBoundingClientRect().right > edge + 0.5).map((el) => named(el) + ' +' + Math.round(el.getBoundingClientRect().right - edge)),
    cut: seen.filter((el) => el.tagName === 'BUTTON' && el.scrollWidth > el.clientWidth + 0.5).map(named),
    dateShort,
  };
}
const out = document.createElement('pre'); out.id = 'result'; out.textContent = JSON.stringify(result); document.body.appendChild(out);`;

interface Measured {
    buttons: number;
    past: string[];
    cut: string[];
    dateShort: number;
}

/** The panel's markup in `state`, as the app draws it. */
async function markup(state: (typeof STATES)[number]): Promise<string> {
    const { container } = render(() => <InitiativesPanel blockId="pane-1" meta={{}} onClose={() => {}} />);
    await waitFor(() => expect(container.textContent).toContain(NAME));
    const press = (words: string) => fireEvent.click([...container.querySelectorAll("button")].find((b) => b.textContent?.trim() === words)!);
    if (state === "editor") press("Edit");
    if (state === "ending") press("End");
    // What was typed lives in the element's value, which its markup does not carry.
    container.querySelectorAll("input").forEach((input) => input.setAttribute("value", input.value));
    const html = container.innerHTML;
    cleanup();
    return html;
}

let measured: Record<string, Measured> = {};

if (BROWSER) beforeAll(async () => {
    const one = {
        id: "i1", name: NAME, aim: "Each change to one of them is made to the other too.", signs: "", until_ms: Date.UTC(2027, 0, 15, 12),
        state: "active", set_by: "person", set_by_name: "", set_at_ms: Date.UTC(2026, 11, 24, 12),
        finding_why: "", finding_at_ms: 0, reminded_at_ms: 0, reminders_paused: false,
    };
    rpc.list.mockResolvedValue({ initiatives: [one], paused: "" });
    const panes: string[] = [];
    for (const state of STATES) {
        const html = await markup(state);
        panes.push(...WIDTHS.map((w) => `<div style="width:${w}px"><div class="swarm-tree" id="${state}-${w}"><div class="swarm-agent-group">${html}</div></div></div>`));
    }
    measured = await measureInBrowser<Record<string, Measured>>(
        BROWSER,
        `<!doctype html><meta charset="utf-8"><style>${styles()}\nbody{margin:0}</style>${panes.join("")}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`,
        { width: 700, height: 4000 }
    );
}, 90_000);

describe.skipIf(!BROWSER)("The initiatives panel in a narrow pane", () => {
    it.each(STATES)("keeps everything inside the pane and nothing cut: %s", (state) => {
        for (const w of WIDTHS) {
            const got = measured[`${state}-${w}`];
            expect(got.buttons, `${state} at ${w} drew no buttons`).toBeGreaterThan(1);
            expect({ past: got.past, cut: got.cut, dateShort: got.dateShort }, `${state} at ${w}`).toEqual({ past: [], cut: [], dateShort: 0 });
        }
    });
});
