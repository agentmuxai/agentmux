// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The composer's mic measured in a real browser (jsdom has no layout): it stays in the message box, level with the
 * text, when a line stands above the box. Skips with no usable browser.
 */

import { join } from "node:path";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import * as sass from "sass";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentViewModel } from "../agent-model";
import { AgentFooter } from "./AgentFooter";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "./layout-browser";

// A button's worth of box: the real one hides itself where there is no voice input.
vi.mock("@/app/element/MicButton", () => ({
    MicButton: () => <span class="mic-button-wrap" style="width:18px;height:18px" />,
}));

afterEach(() => cleanup());

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const css = sass.compile(join(__dirname, "../agent-view.scss")).css;
const TOKENS = `:root{--text-xs:11px;--text-sm:12px;--space-0-5:2px;--space-1:4px;--z-over-content:2;
--border-color:#ccc;--main-bg-color:#fff}body{margin:0;font:13px sans-serif}*{box-sizing:border-box}`;

/** The footer's markup after a send was held, with the line that says so above the box. */
function markupWithALineAboveTheBox(): string {
    const viewModel = {
        blockId: "mic-layout",
        blockAtom: () => ({ meta: {} }),
        voiceTargetRef: { current: null },
        focusTargetRef: { current: null },
        voiceHandle: () => ({}),
    } as unknown as AgentViewModel;
    const { container } = render(() => (
        <AgentFooter
            agentName="Test"
            viewModel={viewModel}
            onSendMessage={() => {}}
            sendHeld={() => "Not sent: this agent is signed out. Your message stays here until you sign in."}
        />
    ));
    const box = screen.getByRole("textbox") as HTMLTextAreaElement;
    fireEvent.input(box, { target: { value: "hello" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(screen.getByRole("status").textContent).toContain("Not sent");
    return container.innerHTML;
}

const MEASURE = `
const box = document.querySelector("textarea").getBoundingClientRect();
const mic = document.querySelector(".mic-button-wrap").getBoundingClientRect();
const out = { above: mic.top - box.top, below: box.bottom - mic.bottom };
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;

describe.skipIf(!BROWSER)("composer mic layout", () => {
    it("is inside the message box while a line stands above it", async () => {
        const html = `<!doctype html><meta charset="utf-8"><style>${TOKENS}${css}</style><body><div class="agent-view" style="width:320px">${markupWithALineAboveTheBox()}</div><script>${MEASURE}</script></body>`;
        const { above, below } = await measureInBrowser<{ above: number; below: number }>(BROWSER!, html, { width: 360, height: 400 });
        expect(above, "mic below the box's top edge").toBeGreaterThanOrEqual(0);
        expect(below, "mic above the box's bottom edge").toBeGreaterThanOrEqual(0);
    }, 90_000);
});
