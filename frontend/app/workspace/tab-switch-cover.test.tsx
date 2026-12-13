// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { __resetTabSwitchCover, beginTabSwitchCover, revealTabSwitchCover, TAB_SWITCH_COVER_FADE_MS } from "@/app/store/tab-switch-cover";

const releases: ReturnType<typeof vi.fn>[] = [];
vi.mock("@/app/platform/pane-overlay", () => ({
    registerPaneOverlay: vi.fn(() => {
        const release = vi.fn();
        releases.push(release);
        return { update: vi.fn(), release };
    }),
    // Resolved at once unless a test holds it: no native pane under the cover is the common case in jsdom.
    flushPaneOverlayClipNow: vi.fn(() => Promise.resolve()),
    overlayMeetsPane: vi.fn(() => false),
    overlayMeetsShownPane: vi.fn(() => false),
}));

import {
    flushPaneOverlayClipNow,
    overlayMeetsPane,
    overlayMeetsShownPane,
    registerPaneOverlay,
} from "@/app/platform/pane-overlay";
import { TabSwitchCover } from "./tab-switch-cover";

let dispose: (() => void) | undefined;
let host: HTMLDivElement;

const coverEl = (): HTMLElement | null => host.querySelector(".tab-switch-cover");

describe("the tab-switch cover on screen", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        __resetTabSwitchCover();
        releases.length = 0;
        vi.mocked(registerPaneOverlay).mockClear();
        vi.mocked(flushPaneOverlayClipNow).mockClear();
        vi.mocked(overlayMeetsPane).mockReturnValue(false);
        vi.mocked(overlayMeetsShownPane).mockReturnValue(false);
        host = document.createElement("div");
        document.body.appendChild(host);
        dispose = render(() => <TabSwitchCover />, host);
    });
    afterEach(() => {
        dispose?.();
        host.remove();
        __resetTabSwitchCover();
        vi.useRealTimers();
    });

    it("is not in the page while no switch is running", () => {
        expect(coverEl()).toBeNull();
        expect(registerPaneOverlay).not.toHaveBeenCalled();
    });

    it("is an opaque overlay with the mark while the switch runs, registered so a native pane is cut under it", () => {
        beginTabSwitchCover("tab-2");
        const el = coverEl();
        expect(el).not.toBeNull();
        expect(el!.hasAttribute("data-pane-overlay")).toBe(true);
        expect(el!.getAttribute("aria-hidden")).toBe("true");
        expect(el!.classList.contains("is-fading")).toBe(false);
        // No native pane under it: the click's own frame is the answer, as before.
        expect(el!.classList.contains("is-held")).toBe(false);
        expect(el!.querySelector("svg")).not.toBeNull();
        // The attribute alone registers nothing outside Windows (pane-overlay-auto.ts runs only there); the
        // explicit registration is what cuts the browser pane on macOS and Linux.
        expect(registerPaneOverlay).toHaveBeenCalledTimes(1);
        expect(vi.mocked(registerPaneOverlay).mock.calls[0][0]).toBe(el);
        // Sent in the click's own task, not at the frame boundary: the host has to cut a native pane before this
        // frame paints, or the page that was on screen draws over the cover for one frame.
        expect(flushPaneOverlayClipNow).toHaveBeenCalledTimes(1);
    });

    it("paints only after the host has cut the pane under it, and two frames have taken that", async () => {
        vi.mocked(overlayMeetsPane).mockReturnValue(true);
        vi.mocked(overlayMeetsShownPane).mockReturnValue(true);
        let clipped: () => void = () => {};
        vi.mocked(flushPaneOverlayClipNow).mockReturnValue(new Promise<void>((resolve) => (clipped = resolve)));
        beginTabSwitchCover("tab-2");
        const el = coverEl()!;
        // A native page draws over the DOM: painting the cover before the host's cut would show the page over it.
        expect(el.classList.contains("is-held")).toBe(true);
        expect(el.classList.contains("is-fading")).toBe(false);

        clipped();
        await Promise.resolve();
        expect(el.classList.contains("is-held")).toBe(true);
        vi.advanceTimersByTime(50); // the two frames the compositor needs to take the cut
        expect(el.classList.contains("is-held")).toBe(false);
    });

    it("paints as soon as the host has cut a pane that is only about to be shown (another tab's)", async () => {
        // The panes of the tab being switched to are placed after the clip's answer, and the host cuts them then.
        vi.mocked(overlayMeetsPane).mockReturnValue(true);
        vi.mocked(overlayMeetsShownPane).mockReturnValue(false);
        let clipped: () => void = () => {};
        vi.mocked(flushPaneOverlayClipNow).mockReturnValue(new Promise<void>((resolve) => (clipped = resolve)));
        beginTabSwitchCover("tab-2");
        await Promise.resolve();
        expect(coverEl()!.classList.contains("is-held")).toBe(true);
        clipped();
        await Promise.resolve();
        await Promise.resolve();
        expect(coverEl()!.classList.contains("is-held")).toBe(false);
    });

    it("paints anyway after the hold's cap, so a host that never answers cannot swallow the click", () => {
        vi.mocked(overlayMeetsPane).mockReturnValue(true);
        vi.mocked(flushPaneOverlayClipNow).mockReturnValue(new Promise<void>(() => {}));
        beginTabSwitchCover("tab-2");
        const el = coverEl()!;
        expect(el.classList.contains("is-held")).toBe(true);
        vi.advanceTimersByTime(200);
        expect(el.classList.contains("is-held")).toBe(false);
    });

    it("fades out for the reveal, then leaves the page and gives the browser panes their hole back", () => {
        beginTabSwitchCover("tab-2");
        revealTabSwitchCover(1);
        expect(coverEl()!.classList.contains("is-fading")).toBe(true);
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS + 100);
        expect(coverEl()).toBeNull();
        expect(releases[0]).toHaveBeenCalledTimes(1);
    });

    it("goes back to opaque when a new switch begins during the fade", () => {
        beginTabSwitchCover("tab-2");
        revealTabSwitchCover(1);
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS / 2);
        beginTabSwitchCover("tab-3");
        expect(coverEl()!.classList.contains("is-fading")).toBe(false);
    });
});
