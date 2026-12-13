// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Why backdrops are off (the Backdrop menu says so): this window's theme, the app's default theme, or the system's forced colors. */

import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ theme: "default", own: false, forced: false }));
vi.mock("../store/window-appearance", () => ({ currentWindowTheme: () => h.theme, settledWindowTheme: () => h.theme, windowHasOwnTheme: () => h.own }));

import { backdropOffReason } from "./usePaneBackdrop";

const realMatchMedia = Object.getOwnPropertyDescriptor(window, "matchMedia");
function stubMatchMedia() {
    Object.defineProperty(window, "matchMedia", { configurable: true, value: (q: string) => ({ matches: h.forced && q.includes("forced-colors"), addEventListener() {}, removeEventListener() {} }) });
}

afterEach(() => {
    h.theme = "default";
    h.own = false;
    h.forced = false;
    if (realMatchMedia) Object.defineProperty(window, "matchMedia", realMatchMedia);
    else delete (window as { matchMedia?: unknown }).matchMedia;
});

describe("why backdrops are off", () => {
    it("is nothing under any other theme, so the menu adds no row", () => {
        stubMatchMedia();
        expect(backdropOffReason()).toBeUndefined();
        h.theme = "dracula";
        h.own = true;
        expect(backdropOffReason()).toBeUndefined();
    });

    it("is the window's theme when High Contrast is this window's own", () => {
        stubMatchMedia();
        h.theme = "high-contrast";
        h.own = true;
        expect(backdropOffReason()).toBe("window-theme");
    });

    it("is the app theme when the window has none of its own and the default is High Contrast", () => {
        stubMatchMedia();
        h.theme = "high-contrast";
        h.own = false;
        expect(backdropOffReason()).toBe("app-theme");
    });

    it("is forced colors when the system has them on, whatever the theme", () => {
        stubMatchMedia();
        h.forced = true;
        expect(backdropOffReason()).toBe("forced-colors");
        h.theme = "high-contrast";
        h.own = true;
        expect(backdropOffReason()).toBe("forced-colors");
    });

    it("reads the theme alone where there is no media query to ask", () => {
        delete (window as { matchMedia?: unknown }).matchMedia;
        h.theme = "high-contrast";
        h.own = true;
        expect(backdropOffReason()).toBe("window-theme");
    });
});
