// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { __resetTabSwitchCover, beginTabSwitchCover, revealTabSwitchCover, TAB_SWITCH_COVER_FADE_MS } from "@/app/store/tab-switch-cover";
import { TabSwitchCover } from "./tab-switch-cover";

let dispose: (() => void) | undefined;
let host: HTMLDivElement;

const coverEl = (): HTMLElement | null => host.querySelector(".tab-switch-cover");

describe("the tab-switch cover on screen", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        __resetTabSwitchCover();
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
    });

    it("is an opaque overlay with the mark while the switch runs, and marks the browser panes under it", () => {
        beginTabSwitchCover("tab-2");
        const el = coverEl();
        expect(el).not.toBeNull();
        // `data-pane-overlay` is what makes the host cut/hide a native browser pane under it.
        expect(el!.hasAttribute("data-pane-overlay")).toBe(true);
        expect(el!.getAttribute("aria-hidden")).toBe("true");
        expect(el!.classList.contains("is-fading")).toBe(false);
        expect(el!.querySelector("svg")).not.toBeNull();
    });

    it("fades out for the reveal, then leaves the page", () => {
        beginTabSwitchCover("tab-2");
        revealTabSwitchCover(1);
        expect(coverEl()!.classList.contains("is-fading")).toBe(true);
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS + 100);
        expect(coverEl()).toBeNull();
    });

    it("goes back to opaque when a new switch begins during the fade", () => {
        beginTabSwitchCover("tab-2");
        revealTabSwitchCover(1);
        vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS / 2);
        beginTabSwitchCover("tab-3");
        expect(coverEl()!.classList.contains("is-fading")).toBe(false);
    });
});
