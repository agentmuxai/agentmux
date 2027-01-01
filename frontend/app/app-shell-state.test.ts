// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Closing the main window deletes its record while the page is still on
 * screen, and the "invalid configuration" startup error used to paint on the
 * way out (SPEC_SHUTDOWN_INVALID_CONFIGURATION_FLASH_2026_09_22 §7–§9). These
 * pin the split: the error is for "never loaded" only; "loaded, now gone" is
 * a teardown and renders no text.
 */

import { describe, expect, it, vi } from "vitest";
import { armUnloadingOffer, appShellState, UNLOADING_OFFER_DELAY_MS } from "./app-shell-state";

describe("appShellState", () => {
    it("renders the app whenever client and window are both present", () => {
        expect(appShellState(true, true, false)).toBe("app");
        expect(appShellState(true, true, true)).toBe("app");
    });

    it("keeps the startup error when the window never loaded", () => {
        expect(appShellState(false, false, false)).toBe("invalid");
        expect(appShellState(true, false, false)).toBe("invalid");
        expect(appShellState(false, true, false)).toBe("invalid");
    });

    it("treats a loaded window losing its client or window as teardown, not an error", () => {
        expect(appShellState(true, false, true)).toBe("unloading");
        expect(appShellState(false, false, true)).toBe("unloading");
        expect(appShellState(false, true, true)).toBe("unloading");
    });

    it("waits five seconds before offering reload for a still-visible unloading page", () => {
        vi.useFakeTimers();
        const show = vi.fn();
        const cleanup = armUnloadingOffer(() => true, () => true, show);

        expect(show).toHaveBeenLastCalledWith(false);
        vi.advanceTimersByTime(UNLOADING_OFFER_DELAY_MS - 1);
        expect(show).toHaveBeenLastCalledWith(false);
        vi.advanceTimersByTime(1);
        expect(show).toHaveBeenLastCalledWith(true);

        cleanup();
        vi.useRealTimers();
    });

    it("cancels the offer when the page returns to app state", () => {
        vi.useFakeTimers();
        const show = vi.fn();
        let unloading = true;
        const cleanup = armUnloadingOffer(() => unloading, () => true, show);

        unloading = false;
        cleanup();
        vi.advanceTimersByTime(UNLOADING_OFFER_DELAY_MS);
        expect(show).toHaveBeenLastCalledWith(false);
        vi.useRealTimers();
    });

    it("does not offer reload while the page is hidden", () => {
        vi.useFakeTimers();
        const show = vi.fn();
        let visible = false;
        const visibilityTarget = new EventTarget();
        const cleanup = armUnloadingOffer(() => true, () => visible, show, visibilityTarget);

        vi.advanceTimersByTime(UNLOADING_OFFER_DELAY_MS);
        expect(show).toHaveBeenLastCalledWith(false);
        visible = true;
        visibilityTarget.dispatchEvent(new Event("visibilitychange"));
        vi.advanceTimersByTime(UNLOADING_OFFER_DELAY_MS - 1);
        expect(show).toHaveBeenLastCalledWith(false);
        vi.advanceTimersByTime(1);
        expect(show).toHaveBeenLastCalledWith(true);
        cleanup();
        vi.useRealTimers();
    });

    it("waits for five visible seconds after becoming visible", () => {
        vi.useFakeTimers();
        const show = vi.fn();
        let visible = false;
        const visibilityTarget = new EventTarget();
        const cleanup = armUnloadingOffer(() => true, () => visible, show, visibilityTarget);

        vi.advanceTimersByTime(20_000);
        visible = true;
        visibilityTarget.dispatchEvent(new Event("visibilitychange"));
        vi.advanceTimersByTime(UNLOADING_OFFER_DELAY_MS - 1);
        expect(show).toHaveBeenLastCalledWith(false);
        vi.advanceTimersByTime(1);
        expect(show).toHaveBeenLastCalledWith(true);

        cleanup();
        vi.useRealTimers();
    });

    it("cancels a visible delay when hidden again", () => {
        vi.useFakeTimers();
        const show = vi.fn();
        let visible = true;
        const visibilityTarget = new EventTarget();
        const cleanup = armUnloadingOffer(() => true, () => visible, show, visibilityTarget);

        vi.advanceTimersByTime(UNLOADING_OFFER_DELAY_MS - 1);
        visible = false;
        visibilityTarget.dispatchEvent(new Event("visibilitychange"));
        vi.advanceTimersByTime(UNLOADING_OFFER_DELAY_MS);
        expect(show).toHaveBeenLastCalledWith(false);

        cleanup();
        vi.useRealTimers();
    });

    it("removes the visibility listener during cleanup", () => {
        vi.useFakeTimers();
        const show = vi.fn();
        let visible = false;
        const visibilityTarget = new EventTarget();
        const cleanup = armUnloadingOffer(() => true, () => visible, show, visibilityTarget);

        cleanup();
        visible = true;
        visibilityTarget.dispatchEvent(new Event("visibilitychange"));
        vi.advanceTimersByTime(UNLOADING_OFFER_DELAY_MS);
        expect(show).toHaveBeenLastCalledWith(false);
        vi.useRealTimers();
    });
});
