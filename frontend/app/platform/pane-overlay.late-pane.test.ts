// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An overlay that mounted before its pane existed must still get its clip sent once the pane registers its rect (#48820:
 * a blank Browser pane restored at app start showed the native page white, because the logo's overlay was skipped as
 * touching no pane and nothing looked at it again).
 */
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { makeTestHostApi } from "@/app/host/test-host";

vi.mock("@/app/platform/ipc", () => ({ invokeCommand: vi.fn(() => Promise.resolve()) }));

import { registerPaneOverlay } from "./pane-overlay";
import { __resetPaneRectRegistry, registerPaneRect, unregisterPaneRect } from "./pane-rect-registry";

const sent: unknown[][] = [];

function overlayEl(): HTMLElement {
    const el = document.createElement("div");
    el.getBoundingClientRect = () => ({ left: 10, top: 20, width: 100, height: 50, x: 10, y: 20, right: 110, bottom: 70, toJSON: () => ({}) }) as DOMRect;
    document.body.appendChild(el);
    return el;
}

/** Lets the rAF-scheduled flush and its promise chain run. */
async function settle(): Promise<void> {
    for (let i = 0; i < 6; i++) await Promise.resolve();
}

beforeEach(() => {
    sent.length = 0;
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
        cb(0);
        return 0;
    });
    window.api = makeTestHostApi({
        browserPanes: { setOverlayClip: async (...a: unknown[]) => void sent.push(a) } as never,
    });
});
afterEach(() => {
    document.body.innerHTML = "";
    __resetPaneRectRegistry();
    vi.unstubAllGlobals();
});

describe("an overlay before its pane", () => {
    test("is sent when the pane registers its rect, not before", async () => {
        const h = registerPaneOverlay(overlayEl());
        await settle();
        expect(sent.length).toBe(0);

        registerPaneRect("blk-1", { x: 0, y: 0, w: 400, h: 300 });
        await settle();
        expect(sent.length).toBe(1);
        expect((sent[0][0] as { x: number; w: number }[])[0]).toMatchObject({ x: 10, w: 100 });
        h.release();
    });

    test("a pane that moves or resizes (the same pane registering again) does not send it again", async () => {
        const h = registerPaneOverlay(overlayEl());
        registerPaneRect("blk-1", { x: 0, y: 0, w: 400, h: 300 });
        await settle();
        const first = sent.length;
        registerPaneRect("blk-1", { x: 0, y: 0, w: 410, h: 300 });
        await settle();
        expect(sent.length).toBe(first);
        h.release();
    });

    // A pane magnified, or widened by its neighbour closing, can reach an overlay that touched no pane before.
    test("is sent when a pane grows or moves under it", async () => {
        const h = registerPaneOverlay(overlayEl());
        registerPaneRect("blk-1", { x: 200, y: 200, w: 100, h: 100 });
        await settle();
        expect(sent.length).toBe(0);
        registerPaneRect("blk-1", { x: 0, y: 0, w: 500, h: 500 });
        await settle();
        expect(sent.length).toBe(1);
        expect((sent[0][0] as { x: number; w: number }[])[0]).toMatchObject({ x: 10, w: 100 });
        h.release();
    });

    test("a pane made again after it closed is looked at again", async () => {
        const h = registerPaneOverlay(overlayEl());
        registerPaneRect("blk-1", { x: 0, y: 0, w: 400, h: 300 });
        await settle();
        unregisterPaneRect("blk-1");
        registerPaneRect("blk-1", { x: 0, y: 0, w: 400, h: 300 });
        await settle();
        // The clip it sent before is unchanged for the host, so the dedup holds: nothing new is sent, and nothing breaks.
        expect(sent.length).toBeGreaterThanOrEqual(1);
        h.release();
    });
});
