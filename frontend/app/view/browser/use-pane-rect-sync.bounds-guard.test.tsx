// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The guard behind "a Browser pane's page never draws outside its pane": for each event that moves or resizes
 * the pane's placeholder, the rectangle the host is sent (device pixels) lies inside the placeholder's visible
 * box at the moment it is sent: cut to the window and to every clipping ancestor, never larger. A page that is
 * late is a page the host has not been told about yet; a page that is told a rectangle bigger than its pane is
 * the page drawn outside its chrome.
 */
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Box = { x: number; y: number; width: number; height: number };
type Sent = { rect: Box; placeholder: Box; clip: Box; dpr: number };

const h = vi.hoisted(() => ({
    sent: [] as unknown[],
    visible: "active" as "active" | "dormant",
}));

vi.mock("./pane-rect-batcher", () => ({
    paneRectBatcher: () => ({
        set: (_id: string, rect: Box) => h.sent.push({ rect: { ...rect } }),
        forget: () => {},
        flushNow: () => {},
    }),
}));
vi.mock("./pane-resize-observer", () => ({ observePaneElement: () => () => {} }));
vi.mock("@/util/app-api", () => ({
    getApi: () => ({ browserPanes: { create: async () => {}, close: async () => {} } }),
}));
vi.mock("@/app/workspace/floater-resize", () => ({ FLOATER_BROWSER_EDGE_INSET: 4 }));
vi.mock("@/app/platform/pane-backend", () => ({ isViewsPanesOnWindows: () => false, panePanelMode: () => "strip" }));
vi.mock("@/app/store/focusManager", () => ({ focusManager: { claimFocusOnMount: () => {} } }));
vi.mock("@/app/block/pane-tab-visibility", () => ({ usePaneTabVisibility: () => () => h.visible }));
vi.mock("@/app/platform/pane-rect-registry", () => ({
    registerPaneRect: () => {},
    unregisterPaneRect: () => {},
    onPaneRectChanged: () => () => {},
}));

import { notifyPaneReflow } from "@/app/platform/pane-anim";
import { usePaneRectSync, type PaneRectSync } from "./use-pane-rect-sync";

const model = {
    blockId: "guard1",
    setPageLive: () => {},
    closed: false,
    urlAtom: () => "https://agentmux.ai/",
    driverAgentAtom: () => undefined,
    allowedOriginsAtom: () => [],
    identityAtom: () => undefined,
} as any;

// The placeholder's own box, and (when `clipped`) the box of an `overflow: hidden` ancestor around it.
let placeholder: Box;
let clipBox: Box | null;
let windowLabel = "main";
// The pane's page is held (a window resize or an in-app drag) and, for a window resize, kept inside its pane.
let heldNow = false;
let keepInsideNow = false;
let sync: PaneRectSync;
const log: Sent[] = [];

function Mount() {
    let ph: HTMLDivElement | undefined;
    sync = usePaneRectSync({
        model,
        placeholderRef: () => ph,
        windowLabel,
        diag: () => {},
        held: () => heldNow,
        keepInside: () => keepInsideNow,
    });
    return (
        <div data-role="clip" style={clipBox ? { "overflow-x": "hidden", "overflow-y": "hidden" } : {}}>
            <div ref={ph} />
        </div>
    );
}

const tick = (ms = 30) => new Promise((r) => setTimeout(r, ms));
const frame = () => new Promise<void>((r) => requestAnimationFrame(() => r()));

/** Records each rectangle the host is sent together with the boxes it must lie inside, as they were then. */
function record(): void {
    const origSet = h.sent.push.bind(h.sent);
    h.sent.push = ((entry: { rect: Box }) => {
        const dpr = window.devicePixelRatio || 1;
        log.push({ rect: entry.rect, placeholder: { ...placeholder }, clip: clipBox ? { ...clipBox } : { x: 0, y: 0, width: window.innerWidth, height: window.innerHeight }, dpr });
        return origSet(entry);
    }) as typeof h.sent.push;
}

/** The sent rectangle, in CSS px, is inside the placeholder, the window and the clipping ancestor (half a device pixel of rounding). */
function expectInside(s: Sent): void {
    if (s.rect.width === 0 && s.rect.height === 0) return; // collapsed: hidden to the host
    const eps = 1 / s.dpr;
    const left = s.rect.x / s.dpr;
    const top = s.rect.y / s.dpr;
    const right = (s.rect.x + s.rect.width) / s.dpr;
    const bottom = (s.rect.y + s.rect.height) / s.dpr;
    const bounds = [
        { l: s.placeholder.x, t: s.placeholder.y, r: s.placeholder.x + s.placeholder.width, b: s.placeholder.y + s.placeholder.height },
        { l: 0, t: 0, r: window.innerWidth, b: window.innerHeight },
        { l: s.clip.x, t: s.clip.y, r: s.clip.x + s.clip.width, b: s.clip.y + s.clip.height },
    ];
    for (const b of bounds) {
        expect(left).toBeGreaterThanOrEqual(b.l - eps);
        expect(top).toBeGreaterThanOrEqual(b.t - eps);
        expect(right).toBeLessThanOrEqual(b.r + eps);
        expect(bottom).toBeLessThanOrEqual(b.b + eps);
    }
}

async function mounted(): Promise<void> {
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        const b = this.dataset.role === "clip" && clipBox ? clipBox : placeholder;
        return { ...b, left: b.x, top: b.y, right: b.x + b.width, bottom: b.y + b.height, toJSON: () => ({}) } as DOMRect;
    });
    render(() => <Mount />);
    await tick();
    sync.syncPosition();
    expect(log.length).toBeGreaterThan(0);
    log.length = 0;
}

beforeEach(() => {
    placeholder = { x: 10, y: 20, width: 300, height: 200 };
    clipBox = null;
    windowLabel = "main";
    heldNow = false;
    keepInsideNow = false;
    h.visible = "active";
    h.sent = [];
    log.length = 0;
    record();
    Object.defineProperty(window, "devicePixelRatio", { value: 1, configurable: true });
    Object.defineProperty(window, "innerWidth", { value: 1024, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 768, configurable: true });
});

afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
});

describe("a Browser pane's page stays inside its pane, for each event that moves it", () => {
    it("a pane resize or a splitter step: the page is sent the pane's new box", async () => {
        await mounted();
        placeholder = { x: 10, y: 20, width: 180, height: 140 };
        sync.syncPosition();
        expect(log).toHaveLength(1);
        expect(log[0].rect).toEqual({ x: 10, y: 20, width: 180, height: 140 });
        log.forEach(expectInside);
    });

    it("a layout change (open, close, split, rebalance): the layout applies the box, pings, and the page lands on it", async () => {
        await mounted();
        // The tiling layout writes the new box synchronously, then pings (pane-anim.ts); the settle window samples it.
        placeholder = { x: 280, y: 20, width: 240, height: 200 };
        notifyPaneReflow();
        await frame();
        await tick(40);
        expect(log.length).toBeGreaterThan(0);
        log.forEach(expectInside);
        expect(log.at(-1)!.rect).toEqual({ x: 280, y: 20, width: 240, height: 200 });
    });

    it("a zoom or a DPI change: the rect follows the new device pixel ratio and stays inside", async () => {
        await mounted();
        for (const dpr of [1.25, 1.5, 2, 3]) {
            Object.defineProperty(window, "devicePixelRatio", { value: dpr, configurable: true });
            placeholder = { x: 10.4, y: 20.6, width: 299.3, height: 199.7 };
            sync.syncPosition();
            // The next ratio sends a different rect for the same box: nudge it so the dedupe lets it through.
            placeholder = { x: 10.4 + dpr / 10, y: 20.6, width: 299.3, height: 199.7 };
            sync.syncPosition();
        }
        expect(log.length).toBeGreaterThan(4);
        log.forEach(expectInside);
    });

    it("a window made smaller than the pane's box (a window resize or move): the page is cut to the window", async () => {
        await mounted();
        placeholder = { x: 800, y: 600, width: 500, height: 400 };
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 800, y: 600, width: 224, height: 168 });
        log.forEach(expectInside);
    });

    it("a scroll that takes the pane partly out of a clipping ancestor: the page is cut to the ancestor", async () => {
        clipBox = { x: 0, y: 100, width: 600, height: 300 };
        await mounted();
        placeholder = { x: 20, y: 60, width: 400, height: 500 }; // spills above and below the ancestor
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 20, y: 100, width: 400, height: 300 });
        log.forEach(expectInside);
    });

    it("a pane scrolled wholly out of its ancestor: the page is hidden, not parked at its old place", async () => {
        clipBox = { x: 0, y: 100, width: 600, height: 300 };
        await mounted();
        placeholder = { x: 20, y: 500, width: 400, height: 200 };
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 0, y: 0, width: 0, height: 0 });
    });

    it("a floating window: the page is inset from the window's edge-resize band, inside its box", async () => {
        windowLabel = "floating-1";
        await mounted();
        placeholder = { x: 0, y: 33, width: 400, height: 300 };
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 4, y: 33, width: 392, height: 296 });
        log.forEach(expectInside);
    });

    it("a floating window with nothing showing (an empty box): the page is hidden, not sent a 1x1 box", async () => {
        windowLabel = "floating-1";
        await mounted();
        placeholder = { x: 0, y: 33, width: 0, height: 0 };
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 0, y: 0, width: 0, height: 0 });
    });

    it("a tab switch (its window tab or pane tab hidden): the page collapses, and returns to the pane's box when shown", async () => {
        await mounted();
        h.visible = "dormant";
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 0, y: 0, width: 0, height: 0 });
        h.visible = "active";
        placeholder = { x: 50, y: 20, width: 300, height: 200 };
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 50, y: 20, width: 300, height: 200 });
        log.forEach(expectInside);
    });

    it("a pane too small to see (a collapsed split): the page is hidden, not sent a 1x1 box", async () => {
        await mounted();
        placeholder = { x: 10, y: 20, width: 0, height: 0 };
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 0, y: 0, width: 0, height: 0 });
    });

    it("a window resize holds the page, and it is still never outside its pane: the held rect cut to the pane", async () => {
        await mounted();
        heldNow = true;
        keepInsideNow = true;
        // The right edge is dragged in: the pane shrinks and its left edge moves right, as when its neighbours scale.
        for (const box of [
            { x: 10, y: 20, width: 260, height: 200 },
            { x: 40, y: 20, width: 230, height: 180 },
            { x: 80, y: 30, width: 150, height: 140 },
        ]) {
            placeholder = box;
            sync.syncPosition();
            log.forEach(expectInside);
        }
        // Cut to the part the held rect and the pane share: never left where it was, over a neighbour.
        expect(log.at(-1)!.rect).toEqual({ x: 80, y: 30, width: 150, height: 140 });
        // The pane grows again: the page does not grow past the size it was held at.
        placeholder = { x: 0, y: 0, width: 600, height: 500 };
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 10, y: 20, width: 300, height: 200 });
        log.forEach(expectInside);
    });

    it("a window resize that leaves the held rect and the pane apart: the page is hidden, not left over a neighbour", async () => {
        await mounted();
        heldNow = true;
        keepInsideNow = true;
        placeholder = { x: 500, y: 400, width: 100, height: 100 };
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 0, y: 0, width: 0, height: 0 });
        // And it is not brought back at the pane's full rect by the next frame of the same resize.
        placeholder = { x: 480, y: 380, width: 140, height: 120 };
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 0, y: 0, width: 0, height: 0 });
    });

    it("the resize ends: the page is sent the pane's rect", async () => {
        await mounted();
        heldNow = true;
        keepInsideNow = true;
        placeholder = { x: 80, y: 30, width: 150, height: 140 };
        sync.syncPosition();
        heldNow = false;
        keepInsideNow = false;
        placeholder = { x: 80, y: 30, width: 400, height: 300 };
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 80, y: 30, width: 400, height: 300 });
        log.forEach(expectInside);
    });

    it("the resize ends with the pane inside the held rect: the page is still sent its rect, and its registry rect is refreshed", async () => {
        await mounted();
        heldNow = true;
        keepInsideNow = true;
        placeholder = { x: 40, y: 20, width: 200, height: 150 }; // inside the held rect
        sync.syncPosition();
        expect(log.at(-1)!.rect).toEqual({ x: 40, y: 20, width: 200, height: 150 });
        heldNow = false;
        keepInsideNow = false;
        sync.syncPosition(); // the pane's own rect equals the last one cut to
        expect(log.at(-1)!.rect).toEqual({ x: 40, y: 20, width: 200, height: 150 });
        expect(sync.pageRectCss()).toEqual({ x: 40, y: 20, w: 200, h: 150 });
    });

    it("an in-app drag holds the page where it is, as before: nothing is sent while the tile moves", async () => {
        await mounted();
        heldNow = true;
        placeholder = { x: 600, y: 300, width: 100, height: 100 };
        sync.syncPosition();
        expect(log).toHaveLength(0);
    });
});
