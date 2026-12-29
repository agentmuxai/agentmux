// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The occurrence part of a search jump: the scroll position that centers an occurrence's text range, with zoom, and
 * the settler's aim choosing that range when the row draws it and falling back to the row's center before it does.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LayoutView } from "@/app/store/agent-pane-layout-store";
import { createPreviewFollow } from "../scroll/preview-follow";
import { createJumpSettler, endIsInView, reachableTop, scrollTopForRange } from "./jump-settler";

const rect = (top: number, height: number): DOMRect => ({
    top,
    height,
    bottom: top + height,
    left: 0,
    right: 0,
    width: 0,
    x: 0,
    y: top,
    toJSON: () => ({}),
}) as DOMRect;

describe("reachableTop", () => {
    const box = (scrollHeight: number, clientHeight: number) => ({ scrollHeight, clientHeight }) as HTMLElement;

    it("is the aim clamped to what the page can scroll to, so a growing page moves it", () => {
        expect(reachableTop(box(1000, 600), 900)).toBe(400);
        expect(reachableTop(box(1500, 600), 900)).toBe(900);
        expect(reachableTop(box(1500, 600), -5)).toBe(0);
    });

    it("leaves the aim alone when the page has no measured height", () => {
        expect(reachableTop(box(0, 0), 900)).toBe(900);
    });
});

describe("endIsInView", () => {
    const at = (scrollTop: number) => ({ scrollHeight: 1000, clientHeight: 400, scrollTop }) as HTMLElement;

    // At a fractional zoom the two heights are each rounded to whole px and the scroll position is not.
    it("takes the end for the end when only rounding keeps it from adding up, and a line further up not", () => {
        expect(endIsInView(at(600))).toBe(true);
        expect(endIsInView(at(598.4))).toBe(true);
        expect(endIsInView(at(590))).toBe(false);
    });
});

describe("scrollTopForRange", () => {
    it("centers the range in the viewport, from the current scroll position", () => {
        const scroller = {
            getBoundingClientRect: () => rect(100, 400),
            scrollTop: 500,
            clientHeight: 400,
        } as unknown as HTMLElement;
        const range = { getBoundingClientRect: () => rect(150, 20) } as unknown as Range;
        // range offset 50 + scroll 500 = 550; centered offset (400 - 20) / 2 = 190 → 360.
        expect(scrollTopForRange(scroller, range, 1)).toBe(360);
    });

    it("divides the zoomed rects by the pane's CSS zoom", () => {
        const scroller = {
            getBoundingClientRect: () => rect(100, 800),
            scrollTop: 500,
            clientHeight: 400,
        } as unknown as HTMLElement;
        const range = { getBoundingClientRect: () => rect(200, 40) } as unknown as Range;
        // At zoom 2, top 200 and box top 100 are 50 CSS px apart; range is 20 CSS px tall.
        expect(scrollTopForRange(scroller, range, 2)).toBe(360);
    });

    it("never asks for a negative scroll position", () => {
        const scroller = {
            getBoundingClientRect: () => rect(100, 400),
            scrollTop: 0,
            clientHeight: 400,
        } as unknown as HTMLElement;
        const range = { getBoundingClientRect: () => rect(100, 20) } as unknown as Range;
        expect(scrollTopForRange(scroller, range, 1)).toBe(0);
    });
});

let frames: FrameRequestCallback[] = [];
function flush(): void {
    for (let guard = 0; frames.length > 0 && guard < 20; guard++) {
        const run = frames;
        frames = [];
        for (const cb of run) cb(0);
    }
}

beforeEach(() => {
    frames = [];
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb) as unknown as number);
    vi.stubGlobal("cancelAnimationFrame", () => {});
});
afterEach(() => {
    vi.unstubAllGlobals();
    cleanupDom();
});
let cleanupDom = (): void => {};

describe("createJumpSettler with a top alignment", () => {
    it("puts the target row's top edge at the top at once, clamped to the real bottom, at any zoom", () => {
        const scroller = document.createElement("div");
        const row = document.createElement("div");
        row.dataset.nodeId = "r";
        row.textContent = "target";
        scroller.append(row);
        document.body.append(scroller);
        Object.defineProperty(scroller, "clientHeight", { value: 400, configurable: true });
        Object.defineProperty(scroller, "scrollHeight", { value: 1000, configurable: true });
        let top = 0;
        Object.defineProperty(scroller, "scrollTop", {
            get: () => top,
            set: (v: number) => {
                top = Math.max(0, Math.min(v, 1000 - 400));
            },
            configurable: true,
        });
        Object.defineProperty(row, "offsetTop", { value: 900, configurable: true });
        cleanupDom = () => scroller.remove();

        let dispose = (): void => {};
        createRoot((d) => {
            dispose = d;
            const s = {
                scrollRef: scroller,
                partition: () => ({ splitIndex: 0 }),
                input: { windowOpen: () => false, pointerHeld: () => false },
                settleNode: null as never,
                jumpToBottom: () => {},
            };
            const settler = createJumpSettler(
                {
                    viewState: { indexOf: () => 0 },
                    layoutView: () => null as unknown as LayoutView,
                    zoomFactor: () => 1.5,
                },
                s
            );
            settler.start("r", undefined, "top");
        });
        // 900 clamps to the true bottom (1000 - 400); no smooth scroll, no bottom spacer.
        expect(top).toBe(600);
        expect(row.offsetTop).toBe(900);
        flush();
        dispose();
    });

    it("uses the layout slice's row.start (unzoomed CSS px) for a virtualized head row", () => {
        const scroller = document.createElement("div");
        document.body.append(scroller);
        Object.defineProperty(scroller, "clientHeight", { value: 400, configurable: true });
        Object.defineProperty(scroller, "scrollHeight", { value: 2000, configurable: true });
        let top = 0;
        Object.defineProperty(scroller, "scrollTop", {
            get: () => top,
            set: (v: number) => {
                top = Math.max(0, Math.min(v, 2000 - 400));
            },
            configurable: true,
        });
        cleanupDom = () => scroller.remove();
        let dispose = (): void => {};
        createRoot((d) => {
            dispose = d;
            const s = {
                scrollRef: scroller,
                partition: () => ({ splitIndex: 2 }),
                input: { windowOpen: () => false, pointerHeld: () => false },
                settleNode: null as never,
                jumpToBottom: () => {},
            };
            const settler = createJumpSettler(
                {
                    viewState: { indexOf: () => 0 },
                    layoutView: () =>
                        ({
                            rows: [{ nodeId: "r", start: 640, height: 120 }],
                            window: { startIndex: 0, endIndex: 0 },
                        }) as unknown as LayoutView,
                    zoomFactor: () => 1,
                },
                s
            );
            settler.start("r", undefined, "top");
        });
        expect(top).toBe(640);
        flush();
        dispose();
    });

    it("follows a row that is not drawn yet when later output moves its estimate", () => {
        const scroller = document.createElement("div");
        document.body.append(scroller);
        Object.defineProperty(scroller, "clientHeight", { value: 400, configurable: true });
        Object.defineProperty(scroller, "scrollHeight", { value: 4000, configurable: true });
        let top = 0;
        Object.defineProperty(scroller, "scrollTop", {
            get: () => top,
            set: (v: number) => {
                top = Math.max(0, Math.min(v, 4000 - 400));
            },
            configurable: true,
        });
        cleanupDom = () => scroller.remove();
        let start = 640;
        let dispose = (): void => {};
        createRoot((d) => {
            dispose = d;
            const s = {
                scrollRef: scroller,
                partition: () => ({ splitIndex: 2 }),
                input: { windowOpen: () => false, pointerHeld: () => false },
                settleNode: null as never,
                jumpToBottom: () => {},
            };
            const settler = createJumpSettler(
                {
                    viewState: { indexOf: () => 0 },
                    layoutView: () =>
                        ({
                            rows: [{ nodeId: "r", start, height: 120 }],
                            window: { startIndex: 0, endIndex: 0 },
                        }) as unknown as LayoutView,
                    zoomFactor: () => 1,
                },
                s
            );
            settler.start("r", undefined, "top");
            expect(top).toBe(640);
            expect(scroller.querySelector("[data-node-id]")).toBeNull();
            start = 1100;
        });
        flush();
        expect(top).toBe(1100);
        dispose();
    });
});

describe("createJumpSettler with an occurrence", () => {
    it("aims at the occurrence's text range once the row draws it", () => {
        const scroller = document.createElement("div");
        const row = document.createElement("div");
        row.dataset.nodeId = "r";
        row.textContent = "one two one";
        scroller.append(row);
        document.body.append(scroller);
        cleanupDom = () => scroller.remove();
        Object.defineProperty(scroller, "clientHeight", { value: 400, configurable: true });
        Object.defineProperty(scroller, "scrollTop", { value: 0, writable: true, configurable: true });
        scroller.getBoundingClientRect = () => rect(0, 400);
        const originalRangeRect = Range.prototype.getBoundingClientRect;
        Range.prototype.getBoundingClientRect = function (this: Range) {
            return rect(this.startOffset === 0 ? 100 : 300, 20);
        };
        cleanupDom = () => {
            scroller.remove();
            Range.prototype.getBoundingClientRect = originalRangeRect;
        };
        let dispose = (): void => {};
        createRoot((d) => {
            dispose = d;
            const s = {
                scrollRef: scroller,
                partition: () => ({ splitIndex: 0 }),
                input: { windowOpen: () => false, pointerHeld: () => false },
                settleNode: null as never,
                jumpToBottom: () => {},
            };
            const settler = createJumpSettler(
                {
                    viewState: { indexOf: () => 0 },
                    layoutView: () => null as unknown as LayoutView,
                    zoomFactor: () => 1,
                },
                s,
                () => "one"
            );
            settler.start("r", 1);
        });
        // Second "one" starts at offset 8: range top 300 → centered 300 - (400 - 20) / 2 = 110.
        expect((scroller as HTMLElement).scrollTop).toBe(110);
        flush();
        dispose();
    });

    it("scrolls a clipped occurrence inside its tool preview before centering the transcript", () => {
        const scroller = document.createElement("div");
        const row = document.createElement("div");
        row.dataset.nodeId = "r";
        const preview = document.createElement("div");
        preview.style.overflowY = "auto";
        preview.textContent = "one two one";
        row.append(preview);
        scroller.append(row);
        document.body.append(scroller);
        let previewScroll = 0;
        Object.defineProperty(preview, "scrollTop", {
            get: () => previewScroll,
            set: (value: number) => {
                previewScroll = value;
            },
            configurable: true,
        });
        Object.defineProperty(preview, "clientHeight", { value: 100, configurable: true });
        Object.defineProperty(preview, "scrollHeight", { value: 400, configurable: true });
        preview.getBoundingClientRect = () => rect(50, 100);
        Object.defineProperty(scroller, "clientHeight", { value: 400, configurable: true });
        Object.defineProperty(scroller, "scrollTop", { value: 500, writable: true, configurable: true });
        scroller.getBoundingClientRect = () => rect(0, 400);
        const originalRangeRect = Range.prototype.getBoundingClientRect;
        Range.prototype.getBoundingClientRect = function (this: Range) {
            // The second occurrence sits far down the preview and moves up as the preview scrolls.
            return this.startOffset === 8 ? rect(300 - previewScroll, 20) : rect(60, 20);
        };
        cleanupDom = () => {
            scroller.remove();
            Range.prototype.getBoundingClientRect = originalRangeRect;
        };
        let dispose = (): void => {};
        createRoot((d) => {
            dispose = d;
            const s = {
                scrollRef: scroller,
                partition: () => ({ splitIndex: 0 }),
                input: { windowOpen: () => false, pointerHeld: () => false },
                settleNode: null as never,
                jumpToBottom: () => {},
            };
            const settler = createJumpSettler(
                {
                    viewState: { indexOf: () => 0 },
                    layoutView: () => null as unknown as LayoutView,
                    zoomFactor: () => 1,
                },
                s,
                () => "one"
            );
            settler.start("r", 1);
        });
        // The preview was scrolled to center its second "one" (box top 50, height 100, range top 300, height 20):
        // 0 + (300 - 50) - (100 - 20) / 2 = 210. The range is then at top 90, so the outer transcript aims at
        // 500 + 90 - (400 - 20) / 2 = 400.
        expect(previewScroll).toBe(210);
        expect((scroller as HTMLElement).scrollTop).toBe(400);
        flush();
        dispose();
    });

    it("revealing a clipped occurrence detaches a still-streaming preview, so the next chunk keeps it there", () => {
        const scroller = document.createElement("div");
        const row = document.createElement("div");
        row.dataset.nodeId = "r";
        const preview = document.createElement("div");
        preview.style.overflowY = "auto";
        preview.textContent = "one two one";
        row.append(preview);
        scroller.append(row);
        document.body.append(scroller);
        let previewScroll = 0;
        Object.defineProperty(preview, "scrollTop", {
            get: () => previewScroll,
            set: (value: number) => {
                previewScroll = value;
            },
            configurable: true,
        });
        Object.defineProperty(preview, "clientHeight", { value: 100, configurable: true });
        Object.defineProperty(preview, "scrollHeight", { value: 400, configurable: true });
        preview.getBoundingClientRect = () => rect(50, 100);
        Object.defineProperty(scroller, "clientHeight", { value: 400, configurable: true });
        Object.defineProperty(scroller, "scrollTop", { value: 500, writable: true, configurable: true });
        scroller.getBoundingClientRect = () => rect(0, 400);
        const originalRangeRect = Range.prototype.getBoundingClientRect;
        Range.prototype.getBoundingClientRect = function (this: Range) {
            // The second occurrence sits far down the preview and moves up as the preview scrolls.
            return this.startOffset === 8 ? rect(300 - previewScroll, 20) : rect(60, 20);
        };
        // The preview is still streaming and following its bottom, as a live tool preview is.
        const follow = createPreviewFollow({ el: () => preview, hidden: () => false, tag: () => "t", following: true });
        const unattach = follow.attach(preview);
        cleanupDom = () => {
            unattach();
            scroller.remove();
            Range.prototype.getBoundingClientRect = originalRangeRect;
        };
        let dispose = (): void => {};
        createRoot((d) => {
            dispose = d;
            const s = {
                scrollRef: scroller,
                partition: () => ({ splitIndex: 0 }),
                input: { windowOpen: () => false, pointerHeld: () => false },
                settleNode: null as never,
                jumpToBottom: () => {},
            };
            const settler = createJumpSettler(
                {
                    viewState: { indexOf: () => 0 },
                    layoutView: () => null as unknown as LayoutView,
                    zoomFactor: () => 1,
                },
                s,
                () => "one"
            );
            settler.start("r", 1);
        });
        expect(previewScroll).toBe(210);
        expect(follow.following()).toBe(false);
        // The next streamed chunk resizes the preview: following would pin it to the new bottom
        // (600 - 100), over the occurrence the search just revealed.
        follow.applyResize({ scrollTop: 210, scrollHeight: 600, clientHeight: 100 });
        expect(previewScroll).toBe(210);
        flush();
        dispose();
    });
});
