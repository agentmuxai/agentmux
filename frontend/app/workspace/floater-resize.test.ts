// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
    FLOATER_BROWSER_EDGE_INSET,
    FLOATER_CLICK_SWALLOW_MS,
    FLOATER_CORNER_RESIZE_SIZE,
    FLOATER_EDGE_BOTTOM,
    FLOATER_EDGE_BOTTOM_LEFT,
    FLOATER_EDGE_BOTTOM_RIGHT,
    FLOATER_EDGE_LEFT,
    FLOATER_EDGE_NONE,
    FLOATER_EDGE_RESIZE_BORDER,
    FLOATER_EDGE_RIGHT,
    FLOATER_EDGE_TOP,
    FLOATER_EDGE_TOP_LEFT,
    FLOATER_EDGE_TOP_RIGHT,
    FLOATER_RESIZE_CURSORS,
    FLOATER_TOP_CORNER_DEPTH,
    FLOATER_TOP_RESIZE_BORDER,
    floaterEdgeDirection,
    isFloaterBandControl,
    floaterEdgeDirectionOver,
    FLOATER_CORNER_OVER_CONTROL,
    swallowNextClick,
} from "./floater-resize";

const W = 800;
const H = 600;
const dir = (x: number, y: number) => floaterEdgeDirection(x, y, W, H);

describe("the floater resize band", () => {
    it("is at least 12 CSS px on the left, right and bottom, and larger than the 8px that was too thin to find", () => {
        expect(FLOATER_EDGE_RESIZE_BORDER).toBeGreaterThanOrEqual(12);
        expect(dir(FLOATER_EDGE_RESIZE_BORDER, H / 2)).toBe(FLOATER_EDGE_LEFT);
        expect(dir(FLOATER_EDGE_RESIZE_BORDER + 1, H / 2)).toBe(FLOATER_EDGE_NONE);
        expect(dir(W - FLOATER_EDGE_RESIZE_BORDER, H / 2)).toBe(FLOATER_EDGE_RIGHT);
        expect(dir(W - FLOATER_EDGE_RESIZE_BORDER - 1, H / 2)).toBe(FLOATER_EDGE_NONE);
        expect(dir(W / 2, H - FLOATER_EDGE_RESIZE_BORDER)).toBe(FLOATER_EDGE_BOTTOM);
        expect(dir(W / 2, H - FLOATER_EDGE_RESIZE_BORDER - 1)).toBe(FLOATER_EDGE_NONE);
    });

    it("keeps the top band shallow so the header buttons below it stay clickable", () => {
        expect(dir(W / 2, FLOATER_TOP_RESIZE_BORDER)).toBe(FLOATER_EDGE_TOP);
        expect(dir(W / 2, FLOATER_TOP_RESIZE_BORDER + 1)).toBe(FLOATER_EDGE_NONE);
        expect(FLOATER_TOP_RESIZE_BORDER).toBeLessThanOrEqual(FLOATER_EDGE_RESIZE_BORDER);
    });

    it("makes each corner a square reaching further along the edges than the edge band is deep", () => {
        const c = FLOATER_CORNER_RESIZE_SIZE;
        expect(c).toBeGreaterThan(FLOATER_EDGE_RESIZE_BORDER);
        // Bottom corners reach c on both axes.
        expect(dir(c, H - c)).toBe(FLOATER_EDGE_BOTTOM_LEFT);
        expect(dir(W - c, H - c)).toBe(FLOATER_EDGE_BOTTOM_RIGHT);
        expect(dir(c + 1, H - c)).toBe(FLOATER_EDGE_NONE);
        expect(dir(c, H - c - 1)).toBe(FLOATER_EDGE_NONE);
        // Top corners reach c along the top edge but only the top-corner depth down.
        expect(dir(c, FLOATER_TOP_CORNER_DEPTH)).toBe(FLOATER_EDGE_TOP_LEFT);
        expect(dir(W - c, FLOATER_TOP_CORNER_DEPTH)).toBe(FLOATER_EDGE_TOP_RIGHT);
        expect(dir(c, FLOATER_TOP_CORNER_DEPTH + 1)).toBe(FLOATER_EDGE_NONE);
    });

    it("reads a point near an edge and a corner as the corner", () => {
        expect(dir(0, 0)).toBe(FLOATER_EDGE_TOP_LEFT);
        expect(dir(W, 0)).toBe(FLOATER_EDGE_TOP_RIGHT);
        expect(dir(0, H)).toBe(FLOATER_EDGE_BOTTOM_LEFT);
        expect(dir(W, H)).toBe(FLOATER_EDGE_BOTTOM_RIGHT);
        expect(dir(5, H - 15)).toBe(FLOATER_EDGE_BOTTOM_LEFT);
        // Along the left edge, past the corner, it is the plain edge.
        expect(dir(5, H - FLOATER_CORNER_RESIZE_SIZE - 1)).toBe(FLOATER_EDGE_LEFT);
    });

    it("finds no band in the middle of the window", () => {
        expect(dir(W / 2, H / 2)).toBe(FLOATER_EDGE_NONE);
        expect(dir(W / 2, 100)).toBe(FLOATER_EDGE_NONE);
    });

    it("has a cursor for every direction, a diagonal one for each corner", () => {
        expect(FLOATER_RESIZE_CURSORS[FLOATER_EDGE_NONE]).toBe("");
        expect(FLOATER_RESIZE_CURSORS[FLOATER_EDGE_LEFT]).toBe("ew-resize");
        expect(FLOATER_RESIZE_CURSORS[FLOATER_EDGE_RIGHT]).toBe("ew-resize");
        expect(FLOATER_RESIZE_CURSORS[FLOATER_EDGE_TOP]).toBe("ns-resize");
        expect(FLOATER_RESIZE_CURSORS[FLOATER_EDGE_BOTTOM]).toBe("ns-resize");
        expect(FLOATER_RESIZE_CURSORS[FLOATER_EDGE_TOP_LEFT]).toBe("nwse-resize");
        expect(FLOATER_RESIZE_CURSORS[FLOATER_EDGE_BOTTOM_RIGHT]).toBe("nwse-resize");
        expect(FLOATER_RESIZE_CURSORS[FLOATER_EDGE_TOP_RIGHT]).toBe("nesw-resize");
        expect(FLOATER_RESIZE_CURSORS[FLOATER_EDGE_BOTTOM_LEFT]).toBe("nesw-resize");
    });

    it("never insets a browser pane's web content deeper than the band, so the band stays reachable", () => {
        expect(FLOATER_BROWSER_EDGE_INSET).toBeLessThanOrEqual(FLOATER_EDGE_RESIZE_BORDER);
    });

    it("lets a pane header's button win over the band: a press or hover on it, or on what is inside it, is not a resize", () => {
        document.body.innerHTML =
            '<div data-role="block-header" id="header"><button id="close"><svg id="glyph"></svg></button><span id="gap"></span><div role="button" id="role"></div></div>';
        const el = (id: string) => document.getElementById(id);
        expect(isFloaterBandControl(el("close"))).toBe(true);
        expect(isFloaterBandControl(el("glyph"))).toBe(true);
        expect(isFloaterBandControl(el("role"))).toBe(true);
        expect(isFloaterBandControl(el("gap"))).toBe(false);
        expect(isFloaterBandControl(el("header"))).toBe(false);
        expect(isFloaterBandControl(null)).toBe(false);
    });

    it("does not let a button in the pane's content win: a sidebar button at the window's edge keeps the band", () => {
        // A floating Files pane's Places list starts at x 0; a toolbar can end at the right or bottom edge.
        document.body.innerHTML =
            '<div data-role="block-header"><button id="close"></button></div><div class="content"><nav><button id="places"><span id="label"></span></button></nav><div role="button" id="tool"></div><footer><button id="foot"></button></footer></div>';
        const el = (id: string) => document.getElementById(id);
        for (const id of ["places", "label", "tool", "foot"]) expect(isFloaterBandControl(el(id))).toBe(false);
        expect(isFloaterBandControl(el("close"))).toBe(true);
    });
    it("lets a top corner's square win over a header control, and nothing else", () => {
        const w = 600, h = 400;
        const c = FLOATER_CORNER_OVER_CONTROL;
        // The very corner of the window starts a resize even with Close under it.
        expect(floaterEdgeDirectionOver(w - 6, 3, w, h, true)).toBe(FLOATER_EDGE_TOP_RIGHT);
        expect(floaterEdgeDirectionOver(w - c, c, w, h, true)).toBe(FLOATER_EDGE_TOP_RIGHT);
        expect(floaterEdgeDirectionOver(c, c, w, h, true)).toBe(FLOATER_EDGE_TOP_LEFT);
        // One px past the square, a control is a click on the control.
        expect(floaterEdgeDirectionOver(w - c - 1, 3, w, h, true)).toBe(FLOATER_EDGE_NONE);
        expect(floaterEdgeDirectionOver(w - 6, c + 1, w, h, true)).toBe(FLOATER_EDGE_NONE);
        // Not at a top corner, a control keeps its whole target: the sides and the bottom corners.
        expect(floaterEdgeDirectionOver(w - 2, h / 2, w, h, true)).toBe(FLOATER_EDGE_NONE);
        expect(floaterEdgeDirectionOver(w - 2, h - 2, w, h, true)).toBe(FLOATER_EDGE_NONE);
    });

    it("is floaterEdgeDirection where no control is under the point", () => {
        const w = 600, h = 400;
        for (const [x, y] of [[w - 6, 3], [w - 30, 3], [2, h / 2], [w / 2, h - 2], [w / 2, h / 2]]) {
            expect(floaterEdgeDirectionOver(x, y, w, h, false)).toBe(floaterEdgeDirection(x, y, w, h));
        }
    });
});

describe("swallowNextClick", () => {
    afterEach(() => {
        vi.useRealTimers();
        document.body.innerHTML = "";
    });
    function closeButton(): { button: HTMLButtonElement; clicks: () => number } {
        const button = document.createElement("button");
        document.body.append(button);
        let n = 0;
        button.addEventListener("click", () => n++);
        return { button, clicks: () => n };
    }

    it("drops the click that follows a resize's release, and only that one", () => {
        const { button, clicks } = closeButton();
        swallowNextClick();
        button.click();
        expect(clicks()).toBe(0);
        button.click();
        expect(clicks()).toBe(1);
    });

    it("lets a click through once its time has passed (the release came outside the window)", () => {
        vi.useFakeTimers();
        const { button, clicks } = closeButton();
        swallowNextClick();
        vi.advanceTimersByTime(FLOATER_CLICK_SWALLOW_MS + 1);
        button.click();
        expect(clicks()).toBe(1);
    });

    it("lets a click through after the next press", () => {
        const { button, clicks } = closeButton();
        swallowNextClick();
        document.dispatchEvent(new Event("pointerdown"));
        button.click();
        expect(clicks()).toBe(1);
    });

    it("can be removed at once", () => {
        const { button, clicks } = closeButton();
        swallowNextClick()();
        button.click();
        expect(clicks()).toBe(1);
    });
});

// The wiring is in the page code: a resize that moved ends by dropping the click on its release; one that did not move
// leaves the click alone (a press on Close at the corner that goes nowhere is still a close).
describe("floater page wiring of the click swallow", () => {
    const page = readFileSync(resolve(__dirname, "floating-pane-workspace.tsx"), "utf8");
    it("swallows the release click only after a move", () => {
        expect(page).toMatch(/moved = true;/);
        expect(page).toMatch(/if \(moved\) swallowNextClick\(\);\s*moved = false;/);
    });
});
