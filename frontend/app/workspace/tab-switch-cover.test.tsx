// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { __resetTabSwitchCover, beginTabSwitchCover, revealTabSwitchCover, TAB_SWITCH_COVER_FADE_MS } from "@/app/store/tab-switch-cover";

const mocks = vi.hoisted(() => ({
    flushNow: vi.fn(),
    rectAccessors: [] as Array<() => { w: number; h: number } | undefined>,
}));
vi.mock("@/app/platform/pane-overlay", () => ({
    flushPaneOverlayClipNow: mocks.flushNow,
    usePaneOverlayRect: (getRect: () => { w: number; h: number } | undefined) => {
        mocks.rectAccessors.push(getRect);
    },
}));

import { TabSwitchCover } from "./tab-switch-cover";

let dispose: (() => void) | undefined;
let host: HTMLDivElement;
let rectSpy: ReturnType<typeof vi.spyOn>;

const coverEl = (): HTMLElement | null => host.querySelector(".tab-switch-cover");
const spinner = (): HTMLElement | null => host.querySelector(".brain-spinner");
const overlayRect = () => mocks.rectAccessors.at(-1)?.();

describe("the tab-switch cover on screen", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        __resetTabSwitchCover();
        mocks.flushNow.mockClear();
        mocks.rectAccessors.length = 0;
        rectSpy = vi
            .spyOn(HTMLElement.prototype, "getBoundingClientRect")
            .mockReturnValue({ x: 10, y: 20, width: 800, height: 600 } as DOMRect);
        host = document.createElement("div");
        document.body.appendChild(host);
        dispose = render(() => <TabSwitchCover />, host);
        // The mount's frame measures the content area once, without the click reading layout.
        vi.advanceTimersByTime(20);
    });
    afterEach(() => {
        dispose?.();
        host.remove();
        __resetTabSwitchCover();
        vi.useRealTimers();
        rectSpy.mockRestore();
    });

    it("stays mounted hidden between switches, with its rect cached and no cut sent", () => {
        const el = coverEl();
        expect(el).not.toBeNull();
        expect(el!.classList.contains("is-hidden")).toBe(true);
        expect(spinner()!.classList.contains("is-flipping")).toBe(false);
        expect(el!.querySelector("svg")).not.toBeNull();
        expect(el!.querySelector(".logo-box")).toBeNull();
        expect(overlayRect()).toBeUndefined();
        expect(mocks.flushNow).not.toHaveBeenCalled();
    });

    it("shows opaque with the mark in the click's task without reading layout, and sends the cached cut", () => {
        rectSpy.mockClear();
        beginTabSwitchCover("tab-2");
        const el = coverEl()!;
        expect(rectSpy).not.toHaveBeenCalled();
        expect(el.classList.contains("is-hidden")).toBe(false);
        expect(el.classList.contains("is-fading")).toBe(false);
        expect(el.getAttribute("aria-hidden")).toBe("true");
        // Turning, the mark is its four boxes; at any other time it is the plain svg (no faces are built).
        expect(el.querySelectorAll(".logo-box")).toHaveLength(4);
        expect(el.querySelector("svg")).toBeNull();
        expect(spinner()!.classList.contains("is-flipping")).toBe(true);
        expect(overlayRect()).toEqual({ x: 10, y: 20, w: 800, h: 600 });
        // Sent in the click's own task, not at the frame boundary: the host has to cut a native pane before this
        // frame paints, or the page that was on screen draws over the cover for one frame.
        expect(mocks.flushNow).toHaveBeenCalledTimes(1);
    });

    it("fades out for the reveal, then hides and gives the browser panes their hole back", () => {
        beginTabSwitchCover("tab-2");
        revealTabSwitchCover(1);
        expect(coverEl()!.classList.contains("is-fading")).toBe(true);
        expect(spinner()!.classList.contains("is-flipping")).toBe(true);
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS + 100);
        expect(coverEl()!.classList.contains("is-hidden")).toBe(true);
        expect(overlayRect()).toBeUndefined();
        expect(spinner()!.classList.contains("is-flipping")).toBe(false);
    });

    it("goes back to opaque when a new switch begins during the fade", () => {
        beginTabSwitchCover("tab-2");
        revealTabSwitchCover(1);
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS / 2);
        beginTabSwitchCover("tab-3");
        expect(coverEl()!.classList.contains("is-fading")).toBe(false);
        expect(coverEl()!.classList.contains("is-hidden")).toBe(false);
        expect(mocks.flushNow).toHaveBeenCalledTimes(2);
    });
});
