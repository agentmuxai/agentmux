// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// SPEC_PANE_CLICK_THROUGH_INPUT_FOCUS_2026_09_23.md §4.1 — the one guard every
// pane-selection focus path consults before moving the caret.

import { afterEach, describe, expect, it, vi } from "vitest";
import { holdPaneFocus } from "@/app/deeplinks/link-focus";
import { eventBelongsToBlock, eventBelongsToPaneOf, focusOnOpen, focusWhenRendered, isEditableTarget, userCaretInBlock } from "./focusutil";

function mountBlock(blockId: string, inner: string): HTMLElement {
    const block = document.createElement("div");
    block.setAttribute("data-blockid", blockId);
    block.innerHTML = inner;
    document.body.appendChild(block);
    return block;
}

describe("userCaretInBlock", () => {
    afterEach(() => {
        document.body.innerHTML = "";
    });

    it.each([
        ["input", `<input id="t" type="text" />`],
        ["textarea", `<textarea id="t"></textarea>`],
        ["select", `<select id="t"><option>a</option></select>`],
    ])("is true for a focused %s inside the block", (_name, html) => {
        mountBlock("A", html);
        document.getElementById("t")!.focus();
        expect(userCaretInBlock("A")).toBe(true);
    });

    it("is true for a focused contenteditable inside the block (CodeMirror)", () => {
        const block = mountBlock("A", `<div id="t" contenteditable="true" tabindex="0"></div>`);
        const el = block.querySelector<HTMLElement>("#t")!;
        // jsdom doesn't compute isContentEditable from the attribute.
        Object.defineProperty(el, "isContentEditable", { value: true });
        el.focus();
        expect(userCaretInBlock("A")).toBe(true);
    });

    it("is false for the block's own dummy-focus input", () => {
        mountBlock("A", `<input id="A-dummy-focus" class="dummy-focus" />`);
        document.getElementById("A-dummy-focus")!.focus();
        expect(userCaretInBlock("A")).toBe(false);
    });

    it("is false when the caret is in a DIFFERENT block", () => {
        mountBlock("A", `<input id="a" />`);
        mountBlock("B", `<input id="b" />`);
        document.getElementById("b")!.focus();
        expect(userCaretInBlock("A")).toBe(false);
    });

    it("is false for a focused button — #3519 still routes the caret to the pane's input", () => {
        mountBlock("A", `<button id="t">go</button>`);
        document.getElementById("t")!.focus();
        expect(userCaretInBlock("A")).toBe(false);
    });

    it("is false for a non-text input type (checkbox)", () => {
        mountBlock("A", `<input id="t" type="checkbox" />`);
        document.getElementById("t")!.focus();
        expect(userCaretInBlock("A")).toBe(false);
    });

    it("is false when nothing is focused", () => {
        mountBlock("A", `<input id="t" />`);
        expect(userCaretInBlock("A")).toBe(false);
    });
});

describe("eventBelongsToPaneOf", () => {
    afterEach(() => {
        document.body.innerHTML = "";
    });

    const keydownFrom = (target: EventTarget): KeyboardEvent => {
        const e = new KeyboardEvent("keydown", { key: "Escape", bubbles: true });
        Object.defineProperty(e, "target", { value: target });
        return e;
    };

    it("is true for an event from inside the same pane", () => {
        const a = mountBlock("A", `<div id="overlay"></div><textarea id="composer"></textarea>`);
        expect(eventBelongsToPaneOf(keydownFrom(a.querySelector("#composer")!), a.querySelector("#overlay"))).toBe(true);
    });

    it("is false for an event from ANOTHER pane — the two-panes-side-by-side leak", () => {
        const a = mountBlock("A", `<div id="overlay"></div>`);
        const b = mountBlock("B", `<textarea id="composer"></textarea>`);
        expect(eventBelongsToPaneOf(keydownFrom(b.querySelector("#composer")!), a.querySelector("#overlay"))).toBe(
            false
        );
    });

    it("attributes a pane-less target (body) to the SELECTED pane only", () => {
        const a = mountBlock("A", `<div id="overlay"></div>`);
        const b = mountBlock("B", `<div id="overlay-b"></div>`);
        b.classList.add("block-focused");
        expect(eventBelongsToPaneOf(keydownFrom(document.body), a.querySelector("#overlay"))).toBe(false);
        expect(eventBelongsToPaneOf(keydownFrom(document.body), b.querySelector("#overlay-b"))).toBe(true);
    });

    it("treats an element outside any pane as global (always true)", () => {
        const loose = document.createElement("div");
        document.body.appendChild(loose);
        const b = mountBlock("B", `<textarea id="composer"></textarea>`);
        expect(eventBelongsToPaneOf(keydownFrom(b.querySelector("#composer")!), loose)).toBe(true);
    });
});

describe("eventBelongsToBlock", () => {
    afterEach(() => {
        document.body.innerHTML = "";
        document.getSelection()?.removeAllRanges();
    });

    const keydownFrom = (target: EventTarget): KeyboardEvent => {
        const e = new KeyboardEvent("keydown", { key: "f", ctrlKey: true, bubbles: true });
        Object.defineProperty(e, "target", { value: target });
        return e;
    };

    it("belongs to the pane the key came from", () => {
        mountBlock("A", `<textarea id="a"></textarea>`);
        const b = mountBlock("B", `<textarea id="b"></textarea>`);
        const e = keydownFrom(b.querySelector("#b")!);
        expect(eventBelongsToBlock(e, "B")).toBe(true);
        expect(eventBelongsToBlock(e, "A")).toBe(false);
    });

    it("ignores a text selection left in ANOTHER pane — the caret's pane wins (Ctrl+F bug)", () => {
        const a = mountBlock("A", `<p id="txt">selected transcript text</p>`);
        const b = mountBlock("B", `<textarea id="b"></textarea>`);
        const range = document.createRange();
        range.selectNodeContents(a.querySelector("#txt")!);
        document.getSelection()!.addRange(range);

        const e = keydownFrom(b.querySelector("#b")!);
        expect(eventBelongsToBlock(e, "A")).toBe(false);
        expect(eventBelongsToBlock(e, "B")).toBe(true);
    });

    it("a key from outside every pane (body) belongs to the SELECTED pane — including via its chrome's block id", () => {
        mountBlock("A", ``);
        const b = mountBlock("B", ``);
        b.classList.add("block-focused");
        const e = keydownFrom(document.body);
        expect(eventBelongsToBlock(e, "A")).toBe(false);
        expect(eventBelongsToBlock(e, "B")).toBe(true);
    });
});

// One copy for the decision and question panels (it used to be written out in
// both). A plain text input counts (#2060).
describe("isEditableTarget", () => {
    it("is true for inputs, textareas and contentEditable", () => {
        expect(isEditableTarget(document.createElement("input"))).toBe(true);
        expect(isEditableTarget(document.createElement("textarea"))).toBe(true);
        // jsdom doesn't implement isContentEditable; a browser derives it.
        const div = document.createElement("div");
        Object.defineProperty(div, "isContentEditable", { value: true });
        expect(isEditableTarget(div)).toBe(true);
    });

    it("is false for anything else, and for no target", () => {
        expect(isEditableTarget(document.createElement("button"))).toBe(false);
        expect(isEditableTarget(document.createElement("div"))).toBe(false);
        expect(isEditableTarget(null)).toBe(false);
    });
});

describe("focusOnOpen", () => {
    it("focuses the element once it is in the document, without scrolling", async () => {
        const input = document.createElement("input");
        const focus = vi.spyOn(input, "focus");
        focusOnOpen(input); // a Solid ref runs before the element is inserted
        document.body.appendChild(input);
        await Promise.resolve();
        expect(document.activeElement).toBe(input);
        expect(focus).toHaveBeenCalledWith({ preventScroll: true });
        input.remove();
    });

    it("waits while a link's place claims the pane's focus, and focuses the place's own field (link-focus.ts F4)", async () => {
        document.body.innerHTML = `<div data-blockid="b1"><input id="filter" /><div id="place"><input id="inside" /></div></div>`;
        const [filter, place, inside] = ["filter", "place", "inside"].map((id) => document.getElementById(id) as HTMLElement);
        holdPaneFocus(place);
        focusOnOpen(filter);
        await Promise.resolve();
        expect(document.activeElement).not.toBe(filter);
        focusOnOpen(inside);
        await Promise.resolve();
        expect(document.activeElement).toBe(inside);
        document.dispatchEvent(new KeyboardEvent("keydown"));
        document.body.innerHTML = "";
    });

    it("selects the existing text when asked (rename fields)", async () => {
        const input = document.createElement("input");
        input.value = "old name";
        document.body.appendChild(input);
        focusOnOpen(input, { select: true });
        await Promise.resolve();
        expect([input.selectionStart, input.selectionEnd]).toEqual([0, 8]);
        input.remove();
    });

    it("does nothing for an element that never made it into the document", async () => {
        const input = document.createElement("input");
        focusOnOpen(input);
        await Promise.resolve();
        expect(document.activeElement).not.toBe(input);
    });
});

describe("focusOnOpen guard", () => {
    afterEach(() => {
        document.body.innerHTML = "";
    });

    // A form that remounts in a background pane must not take the caret from
    // the pane the user is typing in.
    it("leaves a caret the user has in another pane's text field", async () => {
        document.body.innerHTML = `<div data-blockid="a"><textarea id="typing"></textarea></div><div data-blockid="b"><input id="form" /></div>`;
        const typing = document.getElementById("typing") as HTMLTextAreaElement;
        typing.focus();
        focusOnOpen(document.getElementById("form")!);
        await Promise.resolve();
        expect(document.activeElement).toBe(typing);
    });

    it("takes it from a field in the same pane", async () => {
        document.body.innerHTML = `<div data-blockid="a"><textarea id="t"></textarea><input id="form" /></div>`;
        (document.getElementById("t") as HTMLTextAreaElement).focus();
        const form = document.getElementById("form")!;
        focusOnOpen(form);
        await Promise.resolve();
        expect(document.activeElement).toBe(form);
    });

    // Terminal Find is portaled to <body>, outside every pane, and opens over
    // the terminal whose caret it takes.
    it("an input outside the panes takes the caret from a pane", async () => {
        document.body.innerHTML = `<div data-blockid="a"><textarea id="t"></textarea></div><input id="find" />`;
        (document.getElementById("t") as HTMLTextAreaElement).focus();
        const find = document.getElementById("find")!;
        focusOnOpen(find);
        await Promise.resolve();
        expect(document.activeElement).toBe(find);
    });
});

describe("focusWhenRendered", () => {
    it("finds the element after the render that adds it", async () => {
        document.body.innerHTML = `<div id="list"></div>`;
        const list = document.getElementById("list")!;
        focusWhenRendered(() => list.querySelector<HTMLInputElement>("input:last-of-type"));
        list.innerHTML = `<input id="old" /><input id="new" />`; // the "+ Add" render
        await Promise.resolve();
        await Promise.resolve();
        expect(document.activeElement?.id).toBe("new");
        document.body.innerHTML = "";
    });
});
