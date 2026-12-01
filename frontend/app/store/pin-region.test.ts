// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { beforeEach, describe, expect, it } from "vitest";
import { inPinBand, resetPinRegion } from "./pin-region";

function page(): void {
    document.body.innerHTML = `<div data-pin-band><input id="band" /><p id="band-body">b</p></div><div data-pin-area><input id="tab" /><p id="tab-body">t</p></div>`;
}

function press(id: string): void {
    document.getElementById(id)!.dispatchEvent(new Event("pointerdown", { bubbles: true }));
}

beforeEach(() => {
    page();
    (document.activeElement as HTMLElement | null)?.blur();
    resetPinRegion();
});

describe("inPinBand", () => {
    it("follows the focused element when one holds focus", () => {
        (document.getElementById("band") as HTMLInputElement).focus();
        expect(inPinBand()).toBe(true);
        (document.getElementById("tab") as HTMLInputElement).focus();
        expect(inPinBand()).toBe(false);
    });

    it("follows the last press when focus fell to the body: a click on a band pane's body", () => {
        press("band-body");
        expect(inPinBand()).toBe(true);
        press("tab-body");
        expect(inPinBand()).toBe(false);
    });

    it("is false before any press with nothing focused", () => {
        expect(inPinBand()).toBe(false);
    });

    it("lets the focused element win over an older press", () => {
        press("band-body");
        (document.getElementById("tab") as HTMLInputElement).focus();
        expect(inPinBand()).toBe(false);
    });
});
