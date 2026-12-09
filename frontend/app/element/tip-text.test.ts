// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { renderTipText, splitTip } from "./tip-text";

describe("splitTip", () => {
    it("splits a title, a blank line and an explanation", () => {
        expect(splitTip("Pin to window\n\nKeep this pane on screen")).toEqual({
            title: "Pin to window",
            body: "Keep this pane on screen",
        });
    });

    it("keeps further paragraphs in the explanation", () => {
        expect(splitTip("Title\n\nFirst.\n\nSecond.")).toEqual({ title: "Title", body: "First.\n\nSecond." });
    });

    it("leaves a plain tip, a single line break and an empty part alone", () => {
        expect(splitTip("Close")).toBeNull();
        expect(splitTip("line one\nline two")).toBeNull();
        expect(splitTip("\n\nbody only")).toBeNull();
        expect(splitTip("title only\n\n")).toBeNull();
    });
});

describe("renderTipText", () => {
    it("draws the title and the explanation as two parts", () => {
        const panel = document.createElement("div");
        renderTipText(panel, "Pin to window\n\nKeep this pane on screen");
        expect(panel.querySelector(".tip-title")?.textContent).toBe("Pin to window");
        expect(panel.querySelector(".tip-body")?.textContent).toBe("Keep this pane on screen");
    });

    it("draws a plain tip as one text, and a changed tip replaces the last", () => {
        const panel = document.createElement("div");
        renderTipText(panel, "Pin to window\n\nKeep this pane on screen");
        renderTipText(panel, "Close");
        expect(panel.textContent).toBe("Close");
        expect(panel.querySelector(".tip-title")).toBeNull();
        renderTipText(panel, "A\n\nB");
        expect(panel.querySelectorAll(".tip-title,.tip-body")).toHaveLength(2);
    });

    it("leaves the parts alone when the same text is drawn again", () => {
        const panel = document.createElement("div");
        renderTipText(panel, "A\n\nB");
        const title = panel.querySelector(".tip-title");
        renderTipText(panel, "A\n\nB");
        expect(panel.querySelector(".tip-title")).toBe(title);
    });
});
