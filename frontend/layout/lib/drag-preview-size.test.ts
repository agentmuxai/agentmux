// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
    computeDragPreviewSize,
    createDragPreviewIntent,
    DRAG_PREVIEW_FALLBACK,
    DRAG_PREVIEW_HOVER_MS,
    DRAG_PREVIEW_PRESS_MS,
    DRAG_PREVIEW_MAX_PX,
    DRAG_PREVIEW_MIN_PX,
    dragPreviewCursorOffset,
    pressCanStartPaneDrag,
    dragImageChoice,
    headerGrabOffset,
    overPaneHeader,
} from "./drag-preview-size";

const ratio = (s: { width: number; height: number }) => s.width / s.height;

describe("computeDragPreviewSize", () => {
    it("preserves the pane's aspect ratio — the point of the change", () => {
        // A wide terminal must read as wide, not as the old 300x300 square.
        const s = computeDragPreviewSize({ width: 1200, height: 400 });
        expect(ratio(s)).toBeCloseTo(3, 2);
        expect(Math.max(s.width, s.height)).toBe(DRAG_PREVIEW_MAX_PX);
    });

    it("preserves a tall pane's ratio too", () => {
        const s = computeDragPreviewSize({ width: 400, height: 1200 });
        expect(ratio(s)).toBeCloseTo(1 / 3, 2);
        expect(Math.max(s.width, s.height)).toBe(DRAG_PREVIEW_MAX_PX);
    });

    it("caps the longest edge so the ghost can't occlude the drop targets", () => {
        // The reason literal pane size was rejected: a half-screen ghost sits
        // over the split indicators and tab strip you are aiming at.
        const s = computeDragPreviewSize({ width: 3840, height: 2160 });
        expect(s.width).toBe(DRAG_PREVIEW_MAX_PX);
        expect(s.height).toBeLessThan(DRAG_PREVIEW_MAX_PX);
    });

    it("never scales a small pane up", () => {
        const s = computeDragPreviewSize({ width: 200, height: 150 });
        expect(s).toEqual({ width: 200, height: 150 });
    });

    it("floors an extreme ratio's short edge rather than rendering a sliver", () => {
        // 4000x128 (128 = layoutResize.ts's MinNodeSizePx, so the narrowest
        // pane that can really exist) would scale to 360x11.5 — a line, not a
        // pane. Breaking the ratio here is deliberate.
        const s = computeDragPreviewSize({ width: 4000, height: 128 });
        expect(s.height).toBe(DRAG_PREVIEW_MIN_PX);
        expect(s.width).toBe(DRAG_PREVIEW_MAX_PX);
    });

    it("never inflates a pane that is small on BOTH axes", () => {
        // The floor used to be applied unconditionally to each axis, so this
        // came back 96x96 — larger than the pane being dragged. The function
        // does not know about layoutResize.ts's 128px minimum and must not
        // depend on it.
        expect(computeDragPreviewSize({ width: 50, height: 30 })).toEqual({ width: 50, height: 30 });
    });

    it("never lets the floor exceed the pane's own short edge", () => {
        // A downscale DID happen here, so the floor is live — but 50 < 96, and
        // returning 96 would enlarge an axis of a pane that is genuinely 50px.
        const s = computeDragPreviewSize({ width: 4000, height: 50 });
        expect(s).toEqual({ width: DRAG_PREVIEW_MAX_PX, height: 50 });
    });

    it("has no discontinuity at the max-edge boundary", () => {
        // One px of pane width used to flip the ghost from 360x40 to 360x96.
        expect(computeDragPreviewSize({ width: 360, height: 40 })).toEqual(
            computeDragPreviewSize({ width: 361, height: 40 })
        );
    });

    it("falls back to the previous fixed square when the rect is unusable", () => {
        for (const bad of [null, undefined, { width: 0, height: 0 }, { width: NaN, height: 10 }]) {
            expect(computeDragPreviewSize(bad as never)).toEqual(DRAG_PREVIEW_FALLBACK);
        }
    });

    it("returns integral px — a fractional drag image rasterises blurry", () => {
        const s = computeDragPreviewSize({ width: 1000.4, height: 333.3 });
        expect(Number.isInteger(s.width)).toBe(true);
        expect(Number.isInteger(s.height)).toBe(true);
    });
});

describe("dragPreviewCursorOffset", () => {
    it("matches the original formula so the grab point is unchanged at 300x300", () => {
        // Pins the pre-existing behaviour: (300*2 - 300)/2 + 10 = 160.
        const o = dragPreviewCursorOffset({ width: 300, height: 300 }, 2);
        expect(o).toEqual({ x: 160, y: 160 });
    });

    it("scales with the actual image size, not a nominal constant", () => {
        // The failure this prevents: offsets computed from a stale constant
        // while the image is a different size detaches the ghost from cursor.
        const wide = dragPreviewCursorOffset({ width: 360, height: 120 }, 2);
        expect(wide.x).toBe(190);
        expect(wide.y).toBe(70);
    });

    it("treats a missing or nonsense dpr as 1", () => {
        for (const bad of [0, -1, NaN, undefined as unknown as number]) {
            expect(dragPreviewCursorOffset({ width: 300, height: 200 }, bad)).toEqual({ x: 10, y: 10 });
        }
    });
});

describe("createDragPreviewIntent", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("a pointer passing through a pane never rasterises it", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.enter();
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS - 1);
        intent.leave();
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS * 4);
        expect(rasterise).not.toHaveBeenCalled();
    });

    it("a resting hover rasterises once", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.enter();
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS);
        expect(rasterise).toHaveBeenCalledTimes(1);
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS * 4);
        expect(rasterise).toHaveBeenCalledTimes(1);
    });

    it("re-entering restarts the wait", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.enter();
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS - 10);
        intent.enter();
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS - 10);
        expect(rasterise).not.toHaveBeenCalled();
        vi.advanceTimersByTime(10);
        expect(rasterise).toHaveBeenCalledTimes(1);
    });

    it("a press rasterises only once it has been held with no drag started, never at the press itself", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.enter();
        intent.press();
        expect(rasterise).not.toHaveBeenCalled();
        vi.advanceTimersByTime(DRAG_PREVIEW_PRESS_MS - 1);
        expect(rasterise).not.toHaveBeenCalled();
        vi.advanceTimersByTime(1);
        expect(rasterise).toHaveBeenCalledTimes(1);
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS * 4);
        expect(rasterise).toHaveBeenCalledTimes(1);
    });

    it("a drag that starts, or a release, before the wait is over means no raster at all (the press-to-drag stretch is left to the page)", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.press();
        vi.advanceTimersByTime(90);
        intent.leave(); // the drag's start
        vi.advanceTimersByTime(DRAG_PREVIEW_PRESS_MS * 4);
        expect(rasterise).not.toHaveBeenCalled();
    });

    it("a click on the header before the rest was over still leaves the picture made, once the time the rest had left has passed", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.enter();
        vi.advanceTimersByTime(100);
        intent.press();
        vi.advanceTimersByTime(30);
        intent.release(); // a click: no drag started
        expect(rasterise).not.toHaveBeenCalled();
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS - 100 - 1);
        expect(rasterise).not.toHaveBeenCalled();
        vi.advanceTimersByTime(1);
        expect(rasterise).toHaveBeenCalledTimes(1);
    });

    it("no hover raster lands while the button is down, whatever the pointer does over the header (the moment a drag starts)", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.enter();
        vi.advanceTimersByTime(200);
        intent.press();
        // The pointer crosses a child of the header with the button down, and the drag starts 90 ms after the press.
        intent.enter();
        vi.advanceTimersByTime(90);
        intent.leave(); // the drag's start
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS * 4);
        expect(rasterise).not.toHaveBeenCalled();
    });

    it("a release with no hover waiting makes no raster, and a press held long enough makes one that a release does not repeat", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.press();
        intent.release();
        vi.advanceTimersByTime(DRAG_PREVIEW_PRESS_MS * 2);
        expect(rasterise).not.toHaveBeenCalled();
        intent.enter();
        intent.press();
        vi.advanceTimersByTime(DRAG_PREVIEW_PRESS_MS);
        expect(rasterise).toHaveBeenCalledTimes(1);
        intent.release();
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS * 4);
        expect(rasterise).toHaveBeenCalledTimes(1);
    });

    it("a release with no press of its own leaves a running hover to run (a press that began on a button, released over the header)", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.enter();
        vi.advanceTimersByTime(100);
        intent.release();
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS - 100 - 1);
        expect(rasterise).not.toHaveBeenCalled();
        vi.advanceTimersByTime(1);
        expect(rasterise).toHaveBeenCalledTimes(1);
    });

    it("leaving ends the hover that a press set aside", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.enter();
        vi.advanceTimersByTime(100);
        intent.press();
        intent.leave();
        intent.release();
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS * 4);
        expect(rasterise).not.toHaveBeenCalled();
    });

    it("dispose cancels a pending rasterise", () => {
        const rasterise = vi.fn();
        const intent = createDragPreviewIntent(rasterise);
        intent.enter();
        intent.dispose();
        vi.advanceTimersByTime(DRAG_PREVIEW_HOVER_MS * 4);
        expect(rasterise).not.toHaveBeenCalled();
    });
});

describe("pressCanStartPaneDrag", () => {
    const header = () => {
        document.body.innerHTML =
            '<div data-role="block-header"><span class="title">T</span>' +
            '<div class="pane-tab"><button class="close">x</button></div>' +
            '<button class="pane-tab-strip-add">+</button></div><div class="body"><p>text</p></div>';
        return (sel: string) => document.querySelector(sel);
    };

    it("a press on the header's own area can start a pane drag", () => {
        const q = header();
        expect(pressCanStartPaneDrag(q(".title"))).toBe(true);
        expect(pressCanStartPaneDrag(q('[data-role="block-header"]'))).toBe(true);
    });

    it("a press on a tab pill, its close button, or + can't (muxreview P1 on #3940)", () => {
        const q = header();
        expect(pressCanStartPaneDrag(q(".pane-tab"))).toBe(false);
        expect(pressCanStartPaneDrag(q(".pane-tab .close"))).toBe(false);
        expect(pressCanStartPaneDrag(q(".pane-tab-strip-add"))).toBe(false);
    });

    it("a press on a header control can't: Minimize, Close and a menu button are clicks, not drags (#48231)", () => {
        document.body.innerHTML =
            '<div data-role="block-header"><span class="title">T</span><button class="minimize"><svg class="glyph"></svg></button>' +
            '<a class="link" href="#">l</a><div role="button" class="menu">m</div><span data-no-drag class="chip">c</span>' +
            '<span class="pane-grip" role="button">g</span></div>';
        const q = (sel: string) => document.querySelector(sel);
        for (const sel of [".minimize", ".minimize .glyph", ".link", ".menu", ".chip"]) expect(pressCanStartPaneDrag(q(sel)), sel).toBe(false);
        // The grip is a button that is a drag handle first, and the header's own area still drags.
        expect(pressCanStartPaneDrag(q(".pane-grip"))).toBe(true);
        expect(pressCanStartPaneDrag(q(".title"))).toBe(true);
    });

    it("a press in the pane body can't", () => {
        const q = header();
        expect(pressCanStartPaneDrag(q(".body p"))).toBe(false);
        expect(pressCanStartPaneDrag(null)).toBe(false);
    });
});

describe("dragImageChoice", () => {
    const size = { width: 360, height: 220 };
    it("drags a minimized pane as its header, whatever is cached", () => {
        expect(dragImageChoice(true, size, size)).toBe("header");
        expect(dragImageChoice(true, null, { width: 360, height: 33 })).toBe("header");
    });
    it("uses the cached ghost only when it was drawn at the pane's size now", () => {
        expect(dragImageChoice(false, size, { ...size })).toBe("cached");
        // Drawn before a minimize, a restore or a resize: the header, not a picture of the pane as it was.
        expect(dragImageChoice(false, size, { width: 360, height: 33 })).toBe("header");
        expect(dragImageChoice(false, size, { width: 300, height: 220 })).toBe("header");
    });
    it("falls back to the header when nothing is cached yet", () => {
        expect(dragImageChoice(false, undefined, size)).toBe("header");
    });
});

describe("headerGrabOffset", () => {
    const rect = { left: 100, top: 50, width: 180, height: 33 };
    it("holds the header where the drag started", () => {
        expect(headerGrabOffset(rect, { clientX: 140, clientY: 60 })).toEqual({ x: 40, y: 10 });
    });
    it("stays inside the header", () => {
        expect(headerGrabOffset(rect, { clientX: 20, clientY: 500 })).toEqual({ x: 0, y: 33 });
    });
    it("has a small default without a start point", () => {
        expect(headerGrabOffset(rect, undefined)).toEqual({ x: 10, y: 10 });
    });
});

describe("overPaneHeader", () => {
    it("is true in the pane's header and false in its body or nowhere", () => {
        document.body.innerHTML = '<div><div data-role="block-header"><span id="in"></span></div><div id="body"></div></div>';
        expect(overPaneHeader(document.getElementById("in"))).toBe(true);
        expect(overPaneHeader(document.getElementById("body"))).toBe(false);
        expect(overPaneHeader(null)).toBe(false);
    });
});
