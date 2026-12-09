// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { keepFocusOutOfHiddenTab } from "./tab-focus-guard";

/** Three tabs in a row, the middle one hidden: first = a button in tab A (shown), hidden = a button in tab B, last = a button in tab C (shown). */
function build() {
    document.body.innerHTML = `
        <div id="a"><button id="first">a</button></div>
        <div id="b" data-window-tab-hidden=""><button id="hidden">b</button></div>
        <div id="c"><button id="last">c</button></div>`;
    document.body.addEventListener("focusin", keepFocusOutOfHiddenTab);
    return (id: string) => document.getElementById(id) as HTMLButtonElement;
}

describe("keepFocusOutOfHiddenTab", () => {
    let el: (id: string) => HTMLButtonElement;
    beforeEach(() => {
        el = build();
    });
    afterEach(() => {
        document.body.removeEventListener("focusin", keepFocusOutOfHiddenTab);
        document.body.innerHTML = "";
    });

    it("moves focus on to the next control that is on screen when it came from a shown tab, going forward", () => {
        el("first").focus();
        el("hidden").focus();
        expect(document.activeElement).toBe(el("last"));
    });

    it("moves it back to the previous one going backward", () => {
        el("last").focus();
        el("hidden").focus();
        expect(document.activeElement).toBe(el("first"));
    });

    it("wraps at the ends", () => {
        el("last").focus();
        const extra = document.createElement("button");
        document.getElementById("c")!.after(extra);
        document.body.insertAdjacentHTML("beforeend", `<div data-window-tab-hidden=""><button id="tail">t</button></div>`);
        extra.focus();
        el("tail").focus();
        expect(document.activeElement).toBe(el("first"));
    });

    it("takes focus away from a control in a hidden tab that a script focused, with no control to go on from", () => {
        el("hidden").focus();
        expect(document.activeElement).toBe(document.body);
    });

    it("leaves focus in a shown tab alone", () => {
        el("first").focus();
        el("last").focus();
        expect(document.activeElement).toBe(el("last"));
    });
});
