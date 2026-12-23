// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { takeCaretAfterPaint } from "./tab-focus-guard";

const press = (key: string) => document.body.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));

describe("the caret of a window tab just swapped in", () => {
    beforeEach(() => vi.useFakeTimers({ toFake: ["setTimeout", "requestAnimationFrame"] }));
    afterEach(() => {
        vi.runAllTimers();
        vi.useRealTimers();
        document.body.innerHTML = "";
    });

    it("is taken once the frame that shows the tab is drawn", () => {
        const focus = vi.fn();
        takeCaretAfterPaint(focus);
        expect(focus).not.toHaveBeenCalled();
        vi.runAllTimers();
        expect(focus).toHaveBeenCalledTimes(1);
        press("a");
        expect(focus).toHaveBeenCalledTimes(1);
    });

    it("is taken at once by a key typed before then, so the key is not lost", () => {
        const focus = vi.fn();
        takeCaretAfterPaint(focus);
        press("Shift");
        expect(focus).not.toHaveBeenCalled();
        press("A");
        expect(focus).toHaveBeenCalledTimes(1);
        press("b");
        expect(focus).toHaveBeenCalledTimes(1);
    });

    it("is not taken from a field the caret is already in", () => {
        const focus = vi.fn();
        document.body.innerHTML = "<input />";
        takeCaretAfterPaint(focus);
        document.querySelector("input")!.focus();
        press("a");
        expect(focus).not.toHaveBeenCalled();
    });

    it("is taken only for the last tab swapped in", () => {
        const first = vi.fn();
        const last = vi.fn();
        takeCaretAfterPaint(first);
        takeCaretAfterPaint(last);
        press("a");
        vi.runAllTimers();
        expect(first).not.toHaveBeenCalled();
        expect(last).toHaveBeenCalled();
    });
});
