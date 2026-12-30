// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Unit tests for the Phase 1 menu positioning primitive
// (SPEC_MENU_PAINTABLE_AREA_GUARD_2026_05_20 §9).
//
// jsdom returns all-zero rects from getBoundingClientRect, so every test
// stubs the geometry it needs explicitly: window.innerWidth/Height for the
// viewport, the floating menu's rect for its natural size, and per-element
// rects for synthetic native panes.

import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
    computeMenuPosition,
    getNativePaneRects,
    getPaintableArea,
    placementBySide,
    slideToFit,
} from "./menu-position";

const VIEWPORT_W = 1200;
const VIEWPORT_H = 800;

function makeRect(x: number, y: number, w: number, h: number): DOMRect {
    return {
        x,
        y,
        width: w,
        height: h,
        top: y,
        left: x,
        right: x + w,
        bottom: y + h,
        toJSON: () => ({ x, y, width: w, height: h }),
    } as DOMRect;
}

/**
 * A detached element with a fixed size.
 *
 * floating-ui sizes the floating element via `offsetWidth`/`offsetHeight`
 * (its `getCssDimensions`), not `getBoundingClientRect` — jsdom reports 0 for
 * both unless we define them. Stub all three so floating-ui sees a real menu.
 */
function elementWithRect(rect: DOMRect): HTMLElement {
    const el = document.createElement("div");
    el.getBoundingClientRect = () => rect;
    Object.defineProperty(el, "offsetWidth", { value: rect.width, configurable: true });
    Object.defineProperty(el, "offsetHeight", { value: rect.height, configurable: true });
    return el;
}

/** A `.browser-placeholder` mounted in the document with a stubbed rect. */
function mountNativePane(rect: DOMRect): HTMLElement {
    const el = document.createElement("div");
    el.className = "browser-placeholder";
    el.getBoundingClientRect = () => rect;
    document.body.appendChild(el);
    return el;
}

beforeEach(() => {
    window.innerWidth = VIEWPORT_W;
    window.innerHeight = VIEWPORT_H;
    // floating-ui's overflow detection intersects the boundary with the
    // 'viewport' rootBoundary, which it derives from
    // documentElement.clientWidth/Height (and visualViewport). jsdom reports
    // 0 for those, collapsing the effective clip rect to 0x0. Stub them so
    // floating-ui sees a real viewport — this mirrors a real browser.
    Object.defineProperty(document.documentElement, "clientWidth", {
        value: VIEWPORT_W,
        configurable: true,
    });
    Object.defineProperty(document.documentElement, "clientHeight", {
        value: VIEWPORT_H,
        configurable: true,
    });
});

afterEach(() => {
    document.body.innerHTML = "";
});

describe("getNativePaneRects", () => {
    it("returns no rects when there are no browser panes", () => {
        expect(getNativePaneRects()).toEqual([]);
    });

    it("returns the rect of each mounted browser-placeholder", () => {
        mountNativePane(makeRect(100, 100, 400, 300));
        mountNativePane(makeRect(600, 100, 400, 300));
        const rects = getNativePaneRects();
        expect(rects).toHaveLength(2);
        expect(rects[0].width).toBe(400);
    });

    it("skips zero-area placeholders (pane not yet created)", () => {
        mountNativePane(makeRect(0, 0, 0, 0));
        mountNativePane(makeRect(10, 10, 200, 200));
        expect(getNativePaneRects()).toHaveLength(1);
    });
});

describe("getPaintableArea", () => {
    it("is the whole viewport when there are no native panes", () => {
        const { largestFreeRect, rects } = getPaintableArea();
        expect(rects).toEqual([]);
        expect(largestFreeRect.width).toBe(VIEWPORT_W);
        expect(largestFreeRect.height).toBe(VIEWPORT_H);
    });

    it("excludes a pane docked against the right edge", () => {
        // Pane covers the right 400px; largest free rect is the left strip.
        mountNativePane(makeRect(800, 0, 400, VIEWPORT_H));
        const { largestFreeRect } = getPaintableArea();
        expect(largestFreeRect.left).toBe(0);
        expect(largestFreeRect.right).toBe(800);
        expect(largestFreeRect.height).toBe(VIEWPORT_H);
    });

    it("picks the larger free strip when a pane splits the viewport", () => {
        // Pane occupies the bottom 200px → top strip (1200x600) is largest.
        mountNativePane(makeRect(0, 600, VIEWPORT_W, 200));
        const { largestFreeRect } = getPaintableArea();
        expect(largestFreeRect.top).toBe(0);
        expect(largestFreeRect.bottom).toBe(600);
    });
});

describe("computeMenuPosition — window edges (§9)", () => {
    // 200x300 menu; floating-ui reads its natural size off the element rect.
    const menuRect = makeRect(0, 0, 200, 300);

    function menuEl(): HTMLElement {
        return elementWithRect(menuRect);
    }

    it("keeps the menu in-bounds when anchored near the top-left corner", async () => {
        const res = await computeMenuPosition(
            { anchor: { x: 5, y: 5 }, avoidNativePanes: false },
            menuEl(),
        );
        const left = parseInt(res.style.left as string, 10);
        const top = parseInt(res.style.top as string, 10);
        expect(left).toBeGreaterThanOrEqual(0);
        expect(top).toBeGreaterThanOrEqual(0);
    });

    it("shifts the menu back inside when anchored near the right edge", async () => {
        const res = await computeMenuPosition(
            { anchor: { x: VIEWPORT_W - 10, y: 100 }, avoidNativePanes: false },
            menuEl(),
        );
        const left = parseInt(res.style.left as string, 10);
        // Right edge of the 200px-wide menu must not pass the viewport.
        expect(left + 200).toBeLessThanOrEqual(VIEWPORT_W);
    });

    it("flips/shifts the menu up when anchored near the bottom edge", async () => {
        const res = await computeMenuPosition(
            { anchor: { x: 100, y: VIEWPORT_H - 10 }, avoidNativePanes: false },
            menuEl(),
        );
        const top = parseInt(res.style.top as string, 10);
        expect(top + 300).toBeLessThanOrEqual(VIEWPORT_H);
    });

    it("keeps the menu in-bounds anchored near the bottom-right corner", async () => {
        const res = await computeMenuPosition(
            {
                anchor: { x: VIEWPORT_W - 10, y: VIEWPORT_H - 10 },
                avoidNativePanes: false,
            },
            menuEl(),
        );
        const left = parseInt(res.style.left as string, 10);
        const top = parseInt(res.style.top as string, 10);
        expect(left + 200).toBeLessThanOrEqual(VIEWPORT_W);
        expect(top + 300).toBeLessThanOrEqual(VIEWPORT_H);
    });

    it("emits a position:fixed style", async () => {
        const res = await computeMenuPosition(
            { anchor: { x: 100, y: 100 }, avoidNativePanes: false },
            menuEl(),
        );
        expect(res.style.position).toBe("fixed");
    });
});

describe("computeMenuPosition — native pane avoidance (§9)", () => {
    it("offsets the menu away from a synthetic native-pane rect", async () => {
        // Pane covers the right half of the viewport. A menu anchored just
        // left of the pane edge must land entirely inside the left free
        // strip (right edge <= 600), not behind the pane.
        mountNativePane(makeRect(600, 0, 600, VIEWPORT_H));
        const menu = elementWithRect(makeRect(0, 0, 200, 300));

        const res = await computeMenuPosition(
            { anchor: { x: 580, y: 100 }, avoidNativePanes: true },
            menu,
        );
        const left = parseInt(res.style.left as string, 10);
        expect(left + 200).toBeLessThanOrEqual(600);
    });

    it("ignores native panes when avoidNativePanes is false", async () => {
        // Same pane, but avoidance off — the menu may extend past x=600 since
        // only the viewport clamps it. It must still stay within the viewport.
        mountNativePane(makeRect(600, 0, 600, VIEWPORT_H));
        const menu = elementWithRect(makeRect(0, 0, 200, 300));

        const res = await computeMenuPosition(
            { anchor: { x: 580, y: 100 }, avoidNativePanes: false },
            menu,
        );
        const left = parseInt(res.style.left as string, 10);
        // Allowed to overlap the pane region; only the viewport bounds it.
        expect(left + 200).toBeLessThanOrEqual(VIEWPORT_W);
        expect(left + 200).toBeGreaterThan(600);
    });
});

describe("computeMenuPosition — too-tall menu shrink (§5.2 step 1)", () => {
    it("clamps maxHeight below the menu's natural height", async () => {
        // A 200x2000 menu cannot fit in an 800px viewport — size() must emit
        // a maxHeight well under 2000 so the menu scrolls internally.
        const tallMenu = elementWithRect(makeRect(0, 0, 200, 2000));
        const res = await computeMenuPosition(
            { anchor: { x: 100, y: 400 }, avoidNativePanes: false },
            tallMenu,
        );
        expect(res.maxHeight).toBeLessThan(2000);
        expect(res.maxHeight).toBeLessThanOrEqual(VIEWPORT_H);
        expect(res.maxHeight).toBeGreaterThan(0);
    });

    it("clamps maxHeight further when a native pane shrinks the free area", async () => {
        // Pane covers the bottom half → free strip is only 400px tall.
        mountNativePane(makeRect(0, 400, VIEWPORT_W, 400));
        const tallMenu = elementWithRect(makeRect(0, 0, 200, 2000));
        const res = await computeMenuPosition(
            { anchor: { x: 100, y: 50 }, avoidNativePanes: true },
            tallMenu,
        );
        expect(res.maxHeight).toBeLessThanOrEqual(400);
    });
});

describe("computeMenuPosition — a right-click menu taller than the room either side of the point", () => {
    it("slides up to sit whole in the window instead of scrolling below the point", async () => {
        // 600 tall in an 800 window, opened at y=450: 334 below and 434 above, neither holds it, the window does.
        const menu = elementWithRect(makeRect(0, 0, 200, 600));
        const res = await computeMenuPosition({ anchor: { x: 100, y: 450 }, avoidNativePanes: false }, menu);
        const top = parseInt(res.style.top as string, 10);
        expect(top).toBeGreaterThanOrEqual(0);
        expect(top + 600).toBeLessThanOrEqual(VIEWPORT_H);
        expect(res.maxHeight).toBeGreaterThanOrEqual(600);
        expect(res.placement.startsWith("bottom")).toBe(true);
    });

    it("reads a zoomed body in screen pixels: a 600 px body at 50% zoom is 300 px and stays below the point", async () => {
        const shell = elementWithRect(makeRect(0, 0, 200, 300));
        const body = elementWithRect(makeRect(0, 0, 200, 300));
        Object.defineProperty(body, "offsetHeight", { value: 600, configurable: true });
        Object.defineProperty(body, "scrollHeight", { value: 600, configurable: true });
        shell.appendChild(body);
        const res = await computeMenuPosition({ anchor: { x: 100, y: 450 }, avoidNativePanes: false }, shell);
        expect(parseInt(res.style.top as string, 10)).toBe(458);
    });

    it("still scrolls a menu taller than the window, and leaves one under an element anchor to flip", async () => {
        const tall = elementWithRect(makeRect(0, 0, 200, 2000));
        const res = await computeMenuPosition({ anchor: { x: 100, y: 450 }, avoidNativePanes: false }, tall);
        expect(res.maxHeight).toBeLessThan(2000);
        const button = elementWithRect(makeRect(100, 450, 80, 24));
        const menu = elementWithRect(makeRect(0, 0, 200, 600));
        const below = await computeMenuPosition({ anchor: button, avoidNativePanes: false }, menu);
        expect(below.maxHeight).toBeLessThan(600);
    });

    it("slideToFit: just below the point when it fits, else as far up as needed, never above the top gutter", () => {
        const window = makeRect(0, 0, 1000, 800);
        const point = (y: number) => makeRect(100, y, 0, 0);
        expect(slideToFit(window, point(100), 300, 8)).toBe(108);
        expect(slideToFit(window, point(450), 600, 8)).toBe(192);
        expect(slideToFit(window, point(450), 790, 8)).toBe(8);
    });
});

describe("computeMenuPosition — cross-axis offset (Floating UI offset() parity)", () => {
    const menuRect = makeRect(0, 0, 200, 300);

    it("shifts the menu along the cross axis by offsetCrossAxis", async () => {
        // bottom-start placement → cross axis is horizontal. The same anchor
        // with a +40 crossAxis must land 40px further right than with none.
        const base = await computeMenuPosition(
            { anchor: { x: 100, y: 100 }, placement: "bottom-start", avoidNativePanes: false },
            elementWithRect(menuRect),
        );
        const nudged = await computeMenuPosition(
            {
                anchor: { x: 100, y: 100 },
                placement: "bottom-start",
                offsetCrossAxis: 40,
                avoidNativePanes: false,
            },
            elementWithRect(menuRect),
        );
        const baseLeft = parseInt(base.style.left as string, 10);
        const nudgedLeft = parseInt(nudged.style.left as string, 10);
        expect(nudgedLeft - baseLeft).toBe(40);
    });

    it("leaves placement unchanged when no cross-axis offset is given", async () => {
        const a = await computeMenuPosition(
            { anchor: { x: 100, y: 100 }, placement: "bottom-start", avoidNativePanes: false },
            elementWithRect(menuRect),
        );
        const b = await computeMenuPosition(
            {
                anchor: { x: 100, y: 100 },
                placement: "bottom-start",
                offsetCrossAxis: 0,
                avoidNativePanes: false,
            },
            elementWithRect(menuRect),
        );
        expect(a.style.left).toBe(b.style.left);
        expect(a.style.top).toBe(b.style.top);
    });
});

describe("computeMenuPosition — a submenu beside its row", () => {
    // The parent menu's row, and a 222 px wide submenu (the Pane Color list).
    const row = makeRect(105, 100, 188, 24);
    const subRect = makeRect(0, 0, 222, 300);
    const narrow = () => {
        window.innerWidth = 380;
        Object.defineProperty(document.documentElement, "clientWidth", { value: 380, configurable: true });
    };
    const place = () =>
        computeMenuPosition({ anchor: row, placement: "right-start", avoidNativePanes: false }, elementWithRect(subRect));

    it("opens to the right of the row when there is room", async () => {
        const res = await place();
        expect(parseInt(res.style.left as string, 10)).toBeGreaterThanOrEqual(row.right);
        expect(res.placement).toBe("right-start");
    });

    it("opens to the left when only the left has room", async () => {
        window.innerWidth = 600;
        Object.defineProperty(document.documentElement, "clientWidth", { value: 600, configurable: true });
        const res = await computeMenuPosition(
            { anchor: makeRect(380, 100, 188, 24), placement: "right-start", avoidNativePanes: false },
            elementWithRect(subRect),
        );
        const left = parseInt(res.style.left as string, 10);
        expect(res.placement).toBe("left-start");
        expect(left + 222).toBeLessThanOrEqual(380);
    });

    it("stays inside a narrow window when neither side has room, over its parent rather than cut off", async () => {
        narrow();
        const res = await place();
        const left = parseInt(res.style.left as string, 10);
        expect(left).toBeGreaterThanOrEqual(0);
        expect(left + 222).toBeLessThanOrEqual(380);
    });

    it("keeps the same overlap rule for a menu placed to the left of its anchor", async () => {
        narrow();
        const res = await computeMenuPosition(
            { anchor: row, placement: "left-start", avoidNativePanes: false },
            elementWithRect(subRect),
        );
        const left = parseInt(res.style.left as string, 10);
        expect(left).toBeGreaterThanOrEqual(0);
        expect(left + 222).toBeLessThanOrEqual(380);
    });

    it("does not slide a menu below its anchor sideways to cover the anchor", async () => {
        const res = await computeMenuPosition(
            { anchor: makeRect(100, 100, 40, 24), placement: "bottom-start", avoidNativePanes: false },
            elementWithRect(subRect),
        );
        expect(parseInt(res.style.top as string, 10)).toBeGreaterThanOrEqual(124);
    });
});

describe("computeMenuPosition — kept inside a container (browser pane menus)", () => {
    // A pane at x 600..1000, y 100..700, in the 1200x800 window.
    const pane = () => elementWithRect(makeRect(600, 100, 400, 600));
    function menu(w: number, h: number): HTMLElement {
        const el = elementWithRect(makeRect(0, 0, w, h));
        Object.defineProperty(el, "scrollHeight", { value: h, configurable: true });
        return el;
    }
    const at = (res: { style: { left?: unknown; top?: unknown } }) => ({
        left: parseInt(res.style.left as string, 10),
        top: parseInt(res.style.top as string, 10),
    });

    it("opens leftward from a button in the pane's right half, its right edge on the pane's", async () => {
        // Bookmarks in a thin pane sits left of Profile, 40px from the edge.
        const res = await computeMenuPosition(
            { anchor: makeRect(932, 110, 28, 28), containWithin: pane(), alignToAnchorSide: true },
            menu(200, 150),
        );
        expect(res.placement).toBe("bottom-end");
        expect(at(res)).toEqual({ left: 1000 - 200, top: 138 + 8 });
    });

    it("opens rightward from a button in the pane's left half", async () => {
        const res = await computeMenuPosition(
            { anchor: makeRect(610, 110, 28, 28), containWithin: pane(), alignToAnchorSide: true },
            menu(200, 150),
        );
        expect(res.placement).toBe("bottom-start");
        expect(at(res).left).toBe(610);
    });

    it("is moved along the bar to stay inside the pane when it fits", async () => {
        const res = await computeMenuPosition(
            { anchor: makeRect(760, 110, 28, 28), containWithin: pane(), alignToAnchorSide: true },
            menu(300, 150),
        );
        // Start-aligned at 760 it would end at 1060, past the pane.
        expect(at(res).left + 300).toBeLessThanOrEqual(1000);
        expect(at(res).left).toBeGreaterThanOrEqual(600);
    });

    it("runs past a pane too narrow for it on the far side, but stays in the window", async () => {
        const narrow = elementWithRect(makeRect(600, 100, 160, 600));
        const res = await computeMenuPosition(
            { anchor: makeRect(730, 110, 28, 28), containWithin: narrow, alignToAnchorSide: true },
            menu(200, 150),
        );
        expect(res.placement).toBe("bottom-end");
        expect(at(res).left + 200).toBe(760); // the pane's right edge
        expect(at(res).left).toBeLessThan(600);
        expect(at(res).left).toBeGreaterThanOrEqual(0);
    });

    it("stays inside a pane too short for it: the pane's whole height to scroll in, not the sliver under the button", async () => {
        const short = elementWithRect(makeRect(600, 100, 400, 200));
        const res = await computeMenuPosition(
            { anchor: makeRect(960, 110, 28, 28), containWithin: short, alignToAnchorSide: true },
            menu(200, 400),
        );
        // The pane is y 100..300, less the 4px margin: the menu takes 100..296 and never flips above.
        expect(at(res).top).toBe(100);
        expect(res.maxHeight).toBe(196);
        expect(at(res).top + res.maxHeight).toBeLessThanOrEqual(300);
        expect(res.placement).toBe("bottom-end");
    });

    it("slides up over its button, whole, in a pane shorter than 240px that is tall enough for it", async () => {
        const short = elementWithRect(makeRect(600, 100, 400, 200));
        const res = await computeMenuPosition(
            { anchor: makeRect(960, 110, 28, 28), containWithin: short, alignToAnchorSide: true },
            menu(200, 180),
        );
        // Under the button it would end at 326, past the pane: it ends at the pane's bottom less the margin instead.
        expect(at(res).top).toBe(116);
        expect(res.maxHeight).toBe(180);
        expect(at(res).top + 180).toBe(296);
    });

    it("stays inside a pane of any height, down to one the button barely fits in", async () => {
        for (const height of [60, 100, 150, 239, 240, 300]) {
            const pane = elementWithRect(makeRect(600, 100, 400, height));
            const res = await computeMenuPosition(
                { anchor: makeRect(960, 104, 28, 28), containWithin: pane, alignToAnchorSide: true },
                menu(200, 500),
            );
            expect(at(res).top).toBeGreaterThanOrEqual(100);
            expect(at(res).top + res.maxHeight).toBeLessThanOrEqual(100 + height);
        }
    });

    it("caps a tall menu to the room below the button inside the pane when that room is enough", async () => {
        const res = await computeMenuPosition(
            { anchor: makeRect(960, 110, 28, 28), containWithin: pane(), alignToAnchorSide: true },
            menu(200, 900),
        );
        expect(at(res).top).toBe(146);
        expect(res.maxHeight).toBe(696 - 146);
    });

    it("opens above a row near the bottom of the pane when asked to flip, and below it when there is room", async () => {
        const tall = elementWithRect(makeRect(600, 0, 400, 780));
        const nearBottom = await computeMenuPosition(
            { anchor: makeRect(960, 700, 28, 28), containWithin: tall, alignToAnchorSide: true, flipAbove: true },
            menu(200, 300),
        );
        expect(nearBottom.placement).toBe("top-end");
        expect(at(nearBottom).top + 300).toBeLessThanOrEqual(700);
        const roomy = await computeMenuPosition(
            { anchor: makeRect(960, 110, 28, 28), containWithin: tall, alignToAnchorSide: true, flipAbove: true },
            menu(200, 300),
        );
        expect(roomy.placement).toBe("bottom-end");
        // Without the option it never flips.
        const plain = await computeMenuPosition(
            { anchor: makeRect(960, 700, 28, 28), containWithin: tall, alignToAnchorSide: true },
            menu(200, 300),
        );
        expect(plain.placement).toBe("bottom-end");
    });

    /** A panel's shell and body after a pass capped the body: the shell measures the cap until the cap is off. */
    function capped(whole: number, cap: number) {
        const shell = elementWithRect(makeRect(0, 0, 200, cap));
        const body = document.createElement("div");
        body.style.maxHeight = `${cap}px`;
        shell.appendChild(body);
        const height = () => (body.style.maxHeight ? cap : whole);
        Object.defineProperty(shell, "offsetHeight", { get: height, configurable: true });
        Object.defineProperty(shell, "scrollHeight", { get: height, configurable: true });
        return { shell, body };
    }
    const lowRow = () => ({ anchor: makeRect(960, 640, 28, 28), containWithin: elementWithRect(makeRect(600, 0, 400, 780)), alignToAnchorSide: true });

    it("opens above a row when the panel it had capped below it fits there whole", async () => {
        const { shell, body } = capped(300, 60);
        const res = await computeMenuPosition({ ...lowRow(), flipAbove: true }, shell);
        expect(res.placement).toBe("top-end");
        expect(at(res).top + 300).toBe(640 - 8);
        expect(res.maxHeight).toBeGreaterThanOrEqual(300);
        expect(body.style.maxHeight).toBe("60px");
    });

    it("holds a capped panel above its row by the height the room gives it, when the whole of it is taller", async () => {
        const { shell } = capped(900, 632);
        const res = await computeMenuPosition({ ...lowRow(), flipAbove: true }, shell);
        expect(res.placement).toBe("top-end");
        expect(res.height).toBe(res.maxHeight);
        expect(at(res).top).toBeGreaterThanOrEqual(0);
        expect(at(res).top + res.height!).toBe(640 - 8);
    });

    it("slides a capped panel up over its button to show it whole, rather than leave it in the sliver below", async () => {
        const { shell } = capped(300, 60);
        const res = await computeMenuPosition(lowRow(), shell);
        expect(at(res).top + 300).toBe(776);
        expect(res.maxHeight).toBe(300);
    });

    it("keeps a panel above its row inside a window that has become shorter than where the row is", async () => {
        // The window is now 420 tall and its pane with it; the row the panel belongs to is still at 548.
        window.innerHeight = 420;
        Object.defineProperty(document.documentElement, "clientHeight", { value: 420, configurable: true });
        const short = elementWithRect(makeRect(600, 0, 400, 420));
        for (const height of [154, 600]) {
            const res = await computeMenuPosition(
                { anchor: makeRect(960, 548, 28, 28), containWithin: short, alignToAnchorSide: true, flipAbove: true },
                menu(200, height),
            );
            const shown = Math.min(height, res.maxHeight);
            expect(at(res).top).toBeGreaterThanOrEqual(0);
            expect(at(res).top + shown).toBeLessThanOrEqual(416);
            expect(res.maxHeight).toBeLessThanOrEqual(416);
        }
    });

    // A card that fits the window below its row but not the row's pane: the pane is what decides.
    const lowInPane = [
        // Measured in the app: the pane ends at 819 of an 850px window.
        { name: "near the bottom of the window", pane: makeRect(600, 66, 400, 753), button: 659 },
        { name: "in a pane with another pane under it", pane: makeRect(600, 66, 400, 360), button: 380 },
    ];
    for (const { name, pane, button } of lowInPane) {
        it(`opens above a row ${name}, rather than slide over its button`, async () => {
            window.innerHeight = 850;
            Object.defineProperty(document.documentElement, "clientHeight", { value: 850, configurable: true });
            const res = await computeMenuPosition(
                { anchor: makeRect(960, button, 28, 18), containWithin: elementWithRect(pane), alignToAnchorSide: true, flipAbove: true, gutter: 4 },
                menu(200, 151),
            );
            expect(res.placement).toBe("top-end");
            expect(at(res).top + 151).toBe(button - 4);
        });
    }

    it("is capped on the roomier side, off its button, when a panel asked to flip fits neither side", async () => {
        const short = () => elementWithRect(makeRect(600, 100, 400, 200));
        for (const button of [110, 150, 230, 260]) {
            const res = await computeMenuPosition(
                { anchor: makeRect(960, button, 28, 18), containWithin: short(), alignToAnchorSide: true, flipAbove: true, gutter: 4 },
                menu(200, 180),
            );
            const top = at(res).top;
            const bottom = top + Math.min(180, res.maxHeight);
            expect(bottom <= button || top >= button + 18).toBe(true);
            expect(top).toBeGreaterThanOrEqual(100);
            expect(bottom).toBeLessThanOrEqual(296);
        }
    });

    it("picks the side by the anchor's centre", () => {
        const box = makeRect(0, 0, 400, 100);
        expect(placementBySide("bottom-start", makeRect(10, 0, 20, 20), box)).toBe("bottom-start");
        expect(placementBySide("bottom-start", makeRect(370, 0, 20, 20), box)).toBe("bottom-end");
    });
});
