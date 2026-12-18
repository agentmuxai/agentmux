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
import { createJumpSettler, scrollTopForRange } from "./jump-settler";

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
});
