// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// prepare_fill.js, set_date.js and select_option.js, the scripts act.rs runs on the element it was given
// (`this`). The host types wherever the focus is, so prepare_fill must answer ok only for a focused field.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { beforeEach, describe, expect, it } from "vitest";

const script = (name) => {
    const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), name), "utf8");
    return (el, ...args) => new Function(`return (${src});`)().apply(el, args);
};
const prepareFill = script("prepare_fill.js");
const setDate = script("set_date.js");
const selectOption = script("select_option.js");

/** `html` as the page, with the layout calls jsdom has none of. Answers the element with id `f`. */
const page = (html) => {
    document.body.innerHTML = html;
    const el = document.getElementById("f");
    el.scrollIntoView = () => {};
    return el;
};

beforeEach(() => {
    document.body.innerHTML = "";
});

describe("prepare_fill: ok only when the text will land in this field", () => {
    it("focuses and selects an ordinary field", () => {
        const el = page('<input id="f" value="old">');
        expect(prepareFill(el)).toEqual({ ok: true });
        expect(document.activeElement).toBe(el);
        expect([el.selectionStart, el.selectionEnd]).toEqual([0, 3]);
    });

    it("refuses a field the page has removed, and leaves the focus where it was", () => {
        const el = page('<input id="f"><input id="other">');
        document.getElementById("other").focus();
        el.remove();
        expect(prepareFill(el).error).toContain("gone from the page");
        expect(document.activeElement.id).toBe("other");
    });

    it("refuses a field that can't take the focus, as behind a modal dialog", () => {
        const el = page('<input id="f"><dialog open><input id="other"></dialog>');
        document.getElementById("other").focus();
        el.focus = () => {};
        expect(prepareFill(el).error).toContain("didn't take the focus");
        expect(el.hasAttribute("data-agentmux-filled")).toBe(false);
    });

    it("refuses a field whose focus handler sends the focus elsewhere", () => {
        const el = page('<input id="f"><input id="other">');
        el.addEventListener("focus", () => document.getElementById("other").focus());
        expect(prepareFill(el).error).toContain("didn't take the focus");
    });

    it("accepts a field inside a shadow root", () => {
        document.body.innerHTML = "<div></div>";
        const root = document.body.firstChild.attachShadow({ mode: "open" });
        root.innerHTML = "<input>";
        const el = root.firstChild;
        el.scrollIntoView = () => {};
        expect(prepareFill(el)).toEqual({ ok: true });
    });

    it("accepts an element inside editable content whose block takes the focus", () => {
        const el = page('<div id="block" tabindex="0"><p id="f">text</p></div>');
        const block = document.getElementById("block");
        for (const e of [block, el]) Object.defineProperty(e, "isContentEditable", { value: true });
        expect(prepareFill(el)).toEqual({ ok: true });
        expect(document.activeElement).toBe(block);
    });

    it("says an element that takes no text can't be filled", () => {
        const el = page('<div id="f">x</div>');
        expect(prepareFill(el).error).toContain("can't be filled");
    });
});

describe("a removed element is refused, not changed", () => {
    it("select", () => {
        const el = page('<select id="f"><option>One</option><option>Two</option></select>');
        el.remove();
        expect(selectOption(el, "Two").error).toContain("gone from the page");
        expect(el.selectedIndex).toBe(0);
    });

    it("date", () => {
        const el = page('<input id="f" type="date">');
        el.remove();
        expect(setDate(el, "2026-01-02").error).toContain("gone from the page");
        expect(el.value).toBe("");
    });

    it("an element on the page is still set", () => {
        const el = page('<select id="f"><option>One</option><option>Two</option></select>');
        expect(selectOption(el, "Two")).toEqual({ ok: true });
        expect(el.selectedIndex).toBe(1);
    });
});
