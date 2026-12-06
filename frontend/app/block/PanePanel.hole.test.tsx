// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const env = vi.hoisted(() => ({ mode: "hole" as string, rect: undefined as (() => unknown) | undefined, last: undefined as (() => unknown) | undefined }));
vi.mock("@/app/platform/pane-backend", () => ({ panePanelMode: () => env.mode }));
vi.mock("@/app/platform/pane-overlay", () => ({
    usePaneOverlayRect: (get: () => unknown) => {
        env.last = get;
    },
}));

import { PanePanel } from "./PanePanel";

let frames: Array<() => void> = [];
const runFrame = () => {
    const f = frames;
    frames = [];
    f.forEach((cb) => cb());
};

beforeEach(() => {
    env.mode = "hole";
    env.last = undefined;
    frames = [];
    vi.stubGlobal("requestAnimationFrame", (cb: () => void) => frames.push(cb));
    vi.stubGlobal("cancelAnimationFrame", () => {
        frames = [];
    });
    vi.stubGlobal("devicePixelRatio", 1.5);
});

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
});

const spec = { id: "p1", anchor: "bottom-left", size: { w: 60, h: 21 }, inset: 8 } as const;
const stubRect = (el: Element, r: { x: number; y: number; width: number; height: number }) => {
    (el as HTMLElement).getBoundingClientRect = () => ({ ...r, left: r.x, top: r.y, right: r.x + r.width, bottom: r.y + r.height, toJSON() {} }) as DOMRect;
};

describe("PanePanel in hole mode", () => {
    it("cuts the box the browser paints, once a frame has read it", () => {
        const { container } = render(() => <PanePanel {...spec} blockId="b1">x</PanePanel>);
        const el = container.firstElementChild!;
        stubRect(el, { x: 8.3, y: 100, width: 60.1, height: 21 });
        expect(env.last!()).toBeUndefined();
        runFrame();
        // the paint box at 150%: x 12 to 103, y 150 to 182 (device px), as CSS: / 1.5
        expect(env.last!()).toEqual({ x: 12 / 1.5, y: 150 / 1.5, w: 91 / 1.5, h: 32 / 1.5 });
    });

    it("follows the panel when its pane moves", () => {
        const { container } = render(() => <PanePanel {...spec} blockId="b1">x</PanePanel>);
        const el = container.firstElementChild!;
        stubRect(el, { x: 10, y: 100, width: 60, height: 21 });
        runFrame();
        const first = env.last!();
        stubRect(el, { x: 30, y: 100, width: 60, height: 21 });
        runFrame();
        expect(env.last!()).not.toEqual(first);
        expect((env.last!() as { x: number }).x).toBe(45 / 1.5);
    });

    it("cuts nothing when the panel is not ready, without a block, or when the mode is not hole", () => {
        const [ready, setReady] = createSignal(false);
        const { container } = render(() => <PanePanel {...spec} blockId="b1" ready={ready()}>x</PanePanel>);
        stubRect(container.firstElementChild!, { x: 10, y: 100, width: 60, height: 21 });
        runFrame();
        expect(env.last!()).toBeUndefined();
        setReady(true);
        runFrame();
        expect(env.last!()).toBeDefined();
        setReady(false);
        expect(env.last!()).toBeUndefined();

        cleanup();
        render(() => <PanePanel {...spec}>x</PanePanel>);
        runFrame();
        expect(env.last!()).toBeUndefined();

        cleanup();
        env.mode = "strip";
        const strip = render(() => <PanePanel {...spec} blockId="b1">x</PanePanel>);
        stubRect(strip.container.firstElementChild!, { x: 10, y: 100, width: 60, height: 21 });
        runFrame();
        expect(env.last!()).toBeUndefined();
    });

    it("drops the hole when it unmounts", () => {
        const { container, unmount } = render(() => <PanePanel {...spec} blockId="b1">x</PanePanel>);
        stubRect(container.firstElementChild!, { x: 10, y: 100, width: 60, height: 21 });
        runFrame();
        expect(env.last!()).toBeDefined();
        const get = env.last!;
        unmount();
        expect(get()).toBeUndefined();
    });
});
