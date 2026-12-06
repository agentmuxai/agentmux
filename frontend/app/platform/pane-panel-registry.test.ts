// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";
import { clearPanePanels, DEFAULT_STRIP_CSS, PANEL_CLEARANCE_CSS, panelsFor, setPanePanel, stripCssFor } from "./pane-panel-registry";

const tag = { anchor: "bottom-left", size: { w: 61, h: 21 }, inset: 8 } as const;

afterEach(clearPanePanels);

describe("pane panel registry", () => {
    it("holds a pane's panels, and removes one on null", () => {
        setPanePanel("b1", "size-tag", tag);
        setPanePanel("b1", "other", { ...tag, anchor: "top-right" });
        expect(panelsFor("b1")).toHaveLength(2);
        setPanePanel("b1", "size-tag", null);
        expect(panelsFor("b1")).toEqual([{ ...tag, anchor: "top-right" }]);
        setPanePanel("b1", "other", null);
        expect(panelsFor("b1")).toEqual([]);
    });

    it("keeps one pane's panels apart from another's", () => {
        setPanePanel("b1", "size-tag", tag);
        expect(panelsFor("b2")).toEqual([]);
    });

    it("replaces a panel that registers again (its size changed)", () => {
        setPanePanel("b1", "size-tag", tag);
        setPanePanel("b1", "size-tag", { ...tag, size: { w: 80, h: 21 } });
        expect(panelsFor("b1")).toHaveLength(1);
        expect(panelsFor("b1")[0].size.w).toBe(80);
    });

    it("removing a panel that is not there is harmless", () => {
        expect(() => setPanePanel("nope", "x", null)).not.toThrow();
    });

    it("the bottom strip derives from the panel's own size, inset and clearance", () => {
        setPanePanel("b1", "size-tag", tag);
        expect(stripCssFor("b1")).toBe(21 + 8 + PANEL_CLEARANCE_CSS);
        setPanePanel("b1", "size-tag", { ...tag, size: { w: 61, h: 30 } });
        expect(stripCssFor("b1")).toBe(30 + 8 + PANEL_CLEARANCE_CSS);
    });

    it("the strip of the size tag as it is drawn today is the 32 px the page has always left", () => {
        setPanePanel("b1", "size-tag", tag);
        expect(stripCssFor("b1")).toBe(DEFAULT_STRIP_CSS);
    });

    it("takes the tallest of the panels at the bottom, and none from a top panel", () => {
        setPanePanel("b1", "a", tag);
        setPanePanel("b1", "b", { ...tag, size: { w: 40, h: 40 } });
        setPanePanel("b1", "c", { anchor: "top-left", size: { w: 40, h: 90 }, inset: 8 });
        expect(stripCssFor("b1")).toBe(40 + 8 + PANEL_CLEARANCE_CSS);
    });

    it("is nothing while no panel is at the bottom", () => {
        expect(stripCssFor("none")).toBe(0);
        setPanePanel("b1", "top", { anchor: "top-left", size: { w: 40, h: 90 }, inset: 8 });
        expect(stripCssFor("b1")).toBe(0);
    });
});
