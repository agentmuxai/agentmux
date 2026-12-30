// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
    HOLD_ATTR,
    HOLD_H_VAR,
    HOLD_OFF_KEY,
    HOLD_W_VAR,
    HOLD_X_ATTR,
    HOLD_Y_ATTR,
    applyFloaterHold,
    createFloaterEdgeHold,
    holdAnchors,
    holdsFloaterDuringResize,
    releaseFloaterHold,
} from "./floater-edge-hold";

const LEFT = 1, RIGHT = 2, TOP = 3, TOP_LEFT = 4, TOP_RIGHT = 5, BOTTOM = 6, BOTTOM_LEFT = 7, BOTTOM_RIGHT = 8;

/** A floater page root jsdom does not lay out: it reports `w` x `h` as its box. */
function pageRoot(w: number, h: number): HTMLElement {
    const el = document.createElement("div");
    el.className = "floating-pane-workspace";
    el.getBoundingClientRect = () => ({ width: w, height: h, x: 0, y: 0, top: 0, left: 0, right: w, bottom: h, toJSON: () => ({}) });
    document.body.append(el);
    return el;
}

afterEach(() => {
    document.body.innerHTML = "";
});

describe("holdAnchors", () => {
    it("pins the page to the sides the drag does not move", () => {
        expect(holdAnchors(RIGHT)).toEqual({ x: "left", y: "top" });
        expect(holdAnchors(BOTTOM)).toEqual({ x: "left", y: "top" });
        expect(holdAnchors(BOTTOM_RIGHT)).toEqual({ x: "left", y: "top" });
        expect(holdAnchors(LEFT)).toEqual({ x: "right", y: "top" });
        expect(holdAnchors(TOP)).toEqual({ x: "left", y: "bottom" });
        expect(holdAnchors(TOP_LEFT)).toEqual({ x: "right", y: "bottom" });
        expect(holdAnchors(TOP_RIGHT)).toEqual({ x: "left", y: "bottom" });
        expect(holdAnchors(BOTTOM_LEFT)).toEqual({ x: "right", y: "top" });
    });
});

describe("holdsFloaterDuringResize", () => {
    it("holds every floater except one with a browser pane", () => {
        expect(holdsFloaterDuringResize(["kanban"])).toBe(true);
        expect(holdsFloaterDuringResize(["term", "agent"])).toBe(true);
        expect(holdsFloaterDuringResize([])).toBe(true);
        expect(holdsFloaterDuringResize([undefined])).toBe(true);
        expect(holdsFloaterDuringResize(["term", "browser"])).toBe(false);
    });
});

describe("applyFloaterHold and releaseFloaterHold", () => {
    it("pins the page at its size and lets it go", () => {
        const root = pageRoot(600, 400);
        applyFloaterHold(root, LEFT, 600, 400);
        expect(root.hasAttribute(HOLD_ATTR)).toBe(true);
        expect(root.getAttribute(HOLD_X_ATTR)).toBe("right");
        expect(root.getAttribute(HOLD_Y_ATTR)).toBe("top");
        expect(root.style.getPropertyValue(HOLD_W_VAR)).toBe("600px");
        expect(root.style.getPropertyValue(HOLD_H_VAR)).toBe("400px");
        releaseFloaterHold(root);
        expect(root.hasAttribute(HOLD_ATTR)).toBe(false);
        expect(root.hasAttribute(HOLD_X_ATTR)).toBe(false);
        expect(root.style.getPropertyValue(HOLD_W_VAR)).toBe("");
    });
});

describe("createFloaterEdgeHold", () => {
    let root: HTMLElement;
    beforeEach(() => {
        root = pageRoot(520, 340);
    });
    it("holds the page at the first move and releases it at the end", () => {
        const hold = createFloaterEdgeHold(() => ["kanban"]);
        hold.begin(BOTTOM_RIGHT);
        expect(root.hasAttribute(HOLD_ATTR)).toBe(true);
        expect(root.style.getPropertyValue(HOLD_W_VAR)).toBe("520px");
        hold.end(() => {});
        expect(root.hasAttribute(HOLD_ATTR)).toBe(false);
    });

    it("leaves a floater with a browser pane alone", () => {
        const hold = createFloaterEdgeHold(() => ["browser"]);
        hold.begin(RIGHT);
        expect(root.hasAttribute(HOLD_ATTR)).toBe(false);
        hold.end(() => {});
    });

    it("does not hold when it is turned off, and still logs the drag as not held", () => {
        localStorage.setItem(HOLD_OFF_KEY, "off");
        try {
            const hold = createFloaterEdgeHold(() => ["kanban"]);
            const lines: string[] = [];
            hold.begin(RIGHT);
            expect(root.hasAttribute(HOLD_ATTR)).toBe(false);
            for (let i = 0; i < 6; i++) hold.rectSent();
            hold.end((line) => lines.push(line));
            expect(lines.some((l) => l.includes("held=false"))).toBe(true);
        } finally {
            localStorage.removeItem(HOLD_OFF_KEY);
        }
    });

    it("holds once per drag: a later move does not measure again", () => {
        const hold = createFloaterEdgeHold(() => ["kanban"]);
        hold.begin(RIGHT);
        // The window has grown by now; a second begin must not re-pin the page at the new size.
        root.getBoundingClientRect = () => ({ width: 900, height: 340 }) as DOMRect;
        hold.begin(RIGHT);
        expect(root.style.getPropertyValue(HOLD_W_VAR)).toBe("520px");
        hold.end(() => {});
    });

    // The budget: a pointer move costs the page nothing but the call to the host. Once held, no number of moves changes
    // the DOM; only the press and the release do.
    it("changes the DOM only at the press and the release, however many moves there are", () => {
        const hold = createFloaterEdgeHold(() => ["kanban"]);
        hold.begin(BOTTOM_RIGHT);
        const seen: MutationRecord[] = [];
        const observer = new MutationObserver((list) => seen.push(...list));
        observer.observe(document.documentElement, { attributes: true, childList: true, subtree: true, characterData: true });
        for (let i = 0; i < 500; i++) {
            hold.rectSent();
            hold.begin(BOTTOM_RIGHT);
        }
        expect(observer.takeRecords()).toHaveLength(0);
        expect(seen).toHaveLength(0);
        observer.disconnect();
        hold.end(() => {});
    });

    it("logs one line for the host calls of a drag, saying whether the page was held", () => {
        const hold = createFloaterEdgeHold(() => ["kanban"]);
        const lines: string[] = [];
        hold.begin(RIGHT);
        for (let i = 0; i < 8; i++) hold.rectSent();
        hold.end((line) => lines.push(line));
        const host = lines.find((l) => l.startsWith("[perf] floater-border-drag-host"));
        expect(host).toBeDefined();
        expect(host).toContain("held=true");
        expect(host).toContain("set-rect=8");
    });

    it("logs nothing for a press that only clicked", () => {
        const hold = createFloaterEdgeHold(() => ["kanban"]);
        const lines: string[] = [];
        hold.begin(RIGHT);
        hold.rectSent();
        hold.end((line) => lines.push(line));
        expect(lines).toEqual([]);
    });
});

// The wiring is in the page code, not in this module: the edge resize must start the hold at its first move and end it
// with the resize, and the stylesheet must pin the held page. A shape check on the sources, as the repo does for rules
// a render cannot show.
describe("floater page wiring", () => {
    const src = (name: string) => readFileSync(resolve(__dirname, name), "utf8");
    it("starts the hold at the drag's first move and ends it with the resize", () => {
        const page = src("floating-pane-workspace.tsx");
        expect(page).toMatch(/hold\.begin\(dir\);/);
        expect(page).toMatch(/clearEdgeCursor\(\);\s*hold\.end\(\);/);
        expect(page).toMatch(/createRectSender\(label, hold\.rectSent[,)]/);
    });
    it("pins a held page by its sides in the stylesheet", () => {
        const css = src("floating-pane-workspace.scss");
        expect(css).toMatch(/\.floating-pane-workspace\[data-floater-hold\]\s*\{[^}]*position:\s*fixed/);
        expect(css).toContain("var(--floater-hold-w)");
        expect(css).toContain("var(--floater-hold-h)");
    });
});
