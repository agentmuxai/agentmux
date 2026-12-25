// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A new floating window takes keys before its pane can: public/early-boot.js keeps them and types them into the pane.

// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const code = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "..", "..", "public", "early-boot.js"), "utf8");

/** What reached the fields, in order: the text inserted, and "Enter" for each Enter pressed on one. */
let typed: string[] = [];
const insert = vi.fn((_command: string, _ui: boolean, text: string) => {
    typed.push(text);
    return true;
});

function load(search = "?floatingPaneId=p1&windowLabel=floating-1"): void {
    window.history.replaceState(null, "", `/${search}`);
    new Function(code)();
}

/** The pane's hidden input that holds the caret while the pane has nothing to type into. */
function focusAnchor(field: HTMLTextAreaElement): void {
    const anchor = document.createElement("input");
    anchor.className = "dummy-focus";
    field.parentElement!.appendChild(anchor);
    anchor.focus();
}

/** Press `key` where the caret is; true when the page still got it. */
function press(key: string, init: KeyboardEventInit = {}): boolean {
    const target = document.activeElement ?? document.body;
    return target.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init }));
}

const type = (text: string) => [...text].forEach((key) => press(key));

/** A pane's text field, inside a pane, as the app mounts it. */
function paneField(waiting = false): HTMLTextAreaElement {
    const pane = document.createElement("div");
    pane.setAttribute("data-blockid", "p1");
    const wrap = document.createElement("div");
    if (waiting) wrap.setAttribute("data-typing-wait", "");
    const field = document.createElement("textarea");
    field.addEventListener("keydown", (e) => e.key === "Enter" && typed.push("Enter"));
    wrap.appendChild(field);
    pane.appendChild(wrap);
    document.body.appendChild(pane);
    return field;
}

/** The agent picker as a new pane shows it: a filter box, and a card that takes the caret once the agents are listed. */
function picker(): { card: HTMLDivElement; filter: HTMLInputElement } {
    const pane = document.createElement("div");
    pane.setAttribute("data-blockid", "p1");
    const filter = document.createElement("input");
    filter.type = "text";
    filter.setAttribute("data-pane-focus", "");
    filter.addEventListener("keydown", (e) => e.key === "Enter" && typed.push("Enter"));
    const card = document.createElement("div");
    card.setAttribute("data-types-to-filter", "");
    card.tabIndex = 0;
    pane.append(filter, card);
    document.body.appendChild(pane);
    return { card, filter };
}

describe("keys typed into a new floating window before its pane can take them", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        typed = [];
        insert.mockClear();
        document.body.innerHTML = "";
        (document as unknown as { execCommand: typeof insert }).execCommand = insert;
    });
    afterEach(() => {
        // Ends whatever is still keeping keys, so one test's script does not take another's.
        vi.advanceTimersByTime(60_000);
        vi.useRealTimers();
        window.history.replaceState(null, "", "/");
    });

    it("are typed into the pane's field once it has the caret", () => {
        load();
        type("ls -a");
        const field = paneField();
        field.focus();
        vi.advanceTimersByTime(0);
        expect(typed).toEqual(["ls -a"]);
    });

    it("keep what Backspace and Enter did", () => {
        load();
        type("lx");
        press("Backspace");
        type("s");
        press("Enter");
        type("pwd");
        paneField().focus();
        vi.advanceTimersByTime(0);
        // The pane's own handler saw Enter; this field leaves it unhandled, so it is a new line too.
        expect(typed).toEqual(["ls", "Enter", "\n", "pwd"]);
    });

    it("wait while the pane says it cannot take them, and go in when it can", () => {
        load();
        const field = paneField(true);
        field.focus();
        type("ech");
        // The field does not get the key now as well.
        expect(press("o")).toBe(false);
        vi.advanceTimersByTime(0);
        expect(typed).toEqual([]);
        field.parentElement!.removeAttribute("data-typing-wait");
        window.dispatchEvent(new Event("agentmux:typing-ready"));
        vi.advanceTimersByTime(0);
        expect(typed).toEqual(["echo"]);
    });

    it("are not typed into the pane's hidden focus anchor, and still do there what they did", () => {
        load();
        const field = paneField();
        focusAnchor(field);
        // A pane with nothing to type into has shortcuts of its own, so the page still gets the key.
        expect(press("l")).toBe(true);
        press("s");
        vi.advanceTimersByTime(0);
        expect(typed).toEqual([]);
        field.focus();
        vi.advanceTimersByTime(0);
        expect(typed).toEqual(["ls"]);
    });

    it("are dropped once the page acts on one of them: a question answered before its pane has a field", () => {
        load();
        const field = paneField();
        focusAnchor(field);
        const question = (e: Event) => e.preventDefault();
        window.addEventListener("keydown", question, true);
        press("1");
        press("Enter");
        window.removeEventListener("keydown", question, true);
        field.focus();
        vi.advanceTimersByTime(0);
        expect(typed).toEqual([]);
    });

    it("keep no Enter that the page got with a pane up, so nothing is sent a second time", () => {
        load();
        const field = paneField();
        focusAnchor(field);
        // Answered by a handler that does not say it took the keys.
        type("y");
        press("Enter");
        type("more");
        field.focus();
        vi.advanceTimersByTime(0);
        // The text can be seen and removed; nothing typed after the Enter is run on to it.
        expect(typed).toEqual(["y"]);
    });

    it("are dropped when the pane has the caret on something of its own: a read-only view, then its find box", () => {
        load();
        type("q");
        const field = paneField();
        const view = document.createElement("div");
        view.tabIndex = -1;
        field.parentElement!.appendChild(view);
        view.focus();
        vi.advanceTimersByTime(0);
        field.focus();
        vi.advanceTimersByTime(0);
        expect(typed).toEqual([]);
        expect(press("x")).toBe(true);
    });

    it("go in before a key pressed once the pane is ready, which follows by itself", () => {
        load();
        type("ab");
        paneField().focus();
        expect(press("c")).toBe(true);
        expect(typed).toEqual(["ab"]);
        vi.advanceTimersByTime(0);
        expect(typed).toEqual(["ab"]);
    });

    it("are typed once: later keys are the field's own", () => {
        load();
        type("a");
        paneField().focus();
        vi.advanceTimersByTime(0);
        expect(press("b")).toBe(true);
        expect(typed).toEqual(["a"]);
    });

    it("are not taken for a shortcut or an Escape", () => {
        load();
        type("abc");
        expect(press("v", { ctrlKey: true })).toBe(true);
        press("Escape");
        type("d");
        paneField().focus();
        vi.advanceTimersByTime(0);
        expect(typed).toEqual(["d"]);
    });

    it("do not follow a person who is typing in a prompt over the pane", () => {
        load();
        type("ls");
        const prompt = document.createElement("input");
        document.body.appendChild(prompt);
        prompt.focus();
        expect(press("x")).toBe(true);
        paneField().focus();
        vi.advanceTimersByTime(0);
        expect(typed).toEqual([]);
    });

    it("go into the filter box when a picker card takes the caret, which would send letters there itself", () => {
        load();
        type("hello ");
        const { card, filter } = picker();
        card.focus();
        vi.advanceTimersByTime(0);
        expect(document.activeElement).toBe(filter);
        expect(typed).toEqual(["hello "]);
    });

    it("leave a picker card the caret when nothing was typed before it", () => {
        load();
        const { card } = picker();
        card.focus();
        vi.advanceTimersByTime(0);
        expect(document.activeElement).toBe(card);
        expect(typed).toEqual([]);
    });

    it("go into the filter box only up to an Enter, so keys typed ahead start no agent", () => {
        load();
        type("ko");
        press("Enter");
        type("rp");
        picker().card.focus();
        vi.advanceTimersByTime(0);
        expect(typed).toEqual(["ko"]);
    });

    it("are left alone in every other window", () => {
        for (const search of ["", "?pane-pool=1&floatingPaneId=p1", "?workspaceId=w"]) {
            load(search);
            expect(press("a")).toBe(true);
        }
    });
});
