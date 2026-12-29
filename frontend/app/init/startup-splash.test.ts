// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The startup splash's fade: the long cross-fade for a cold start, a short one
 * for a promoted pool window (tear-off), whose content is ready when the gate
 * lifts. SPEC_TEAROFF_PAINT_LATENCY_2026_09_30.md phase 1.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

function mountSplash(): HTMLElement {
    const el = document.createElement("div");
    el.id = "startup-loading";
    document.body.appendChild(el);
    return el;
}

beforeEach(() => {
    vi.resetModules();
    vi.useFakeTimers();
});
afterEach(() => {
    vi.useRealTimers();
    document.getElementById("startup-loading")?.remove();
});

describe("startup splash fade", () => {
    it("a cold start keeps the stylesheet's fade and removes the splash after it", async () => {
        const { fadeOutStartupSplash } = await import("./startup-splash");
        const el = mountSplash();
        fadeOutStartupSplash();
        expect(el.classList.contains("fading")).toBe(true);
        expect(el.style.transitionDuration).toBe("");
        vi.advanceTimersByTime(200 + 120);
        expect(document.getElementById("startup-loading")).toBeNull();
    });

    it("a promoted pool window fades quickly and reports its reveal once", async () => {
        const { fadeOutStartupSplash, markPoolPromoted } = await import("./startup-splash");
        const onReveal = vi.fn();
        markPoolPromoted(onReveal);
        const el = mountSplash();
        fadeOutStartupSplash();
        expect(el.style.transitionDuration).toBe("90ms");
        expect(onReveal).toHaveBeenCalledOnce();
        vi.advanceTimersByTime(90 + 120);
        expect(document.getElementById("startup-loading")).toBeNull();
        fadeOutStartupSplash();
        expect(onReveal).toHaveBeenCalledOnce();
    });

    // SPEC_WINDOW_OPEN_LATENCY_AND_WARM_POOLS_2026_10_13.md §2.3: a cold
    // floating pane reports its reveal so the host refills the pane pool.
    it("a cold window's reveal callback runs once, with the cold start's fade kept", async () => {
        const { fadeOutStartupSplash, onStartupReveal } = await import("./startup-splash");
        const onReveal = vi.fn();
        onStartupReveal(onReveal);
        const el = mountSplash();
        expect(onReveal).not.toHaveBeenCalled();
        fadeOutStartupSplash();
        expect(onReveal).toHaveBeenCalledOnce();
        expect(el.style.transitionDuration).toBe("");
        fadeOutStartupSplash();
        expect(onReveal).toHaveBeenCalledOnce();
    });

    it("with the splash already gone nothing happens", async () => {
        const { fadeOutStartupSplash, markPoolPromoted } = await import("./startup-splash");
        const onReveal = vi.fn();
        markPoolPromoted(onReveal);
        fadeOutStartupSplash();
        expect(onReveal).not.toHaveBeenCalled();
    });

    it("covers the splash with the torn-off pane's picture, which fades out with it", async () => {
        const { fadeOutStartupSplash, markPoolPromoted, showTearOffSnapshot } = await import("./startup-splash");
        markPoolPromoted();
        const el = mountSplash();
        showTearOffSnapshot("AAAA");
        const img = el.querySelector("img")!;
        expect(img.src).toBe("data:image/jpeg;base64,AAAA");
        expect(img.style.position).toBe("absolute");
        fadeOutStartupSplash();
        vi.advanceTimersByTime(90 + 120);
        expect(document.getElementById("startup-loading")).toBeNull();
    });

    it("once the splash is fading, a late picture isn't shown, but the host still hears back", async () => {
        const { fadeOutStartupSplash, showTearOffSnapshot } = await import("./startup-splash");
        const el = mountSplash();
        fadeOutStartupSplash();
        const onShown = vi.fn();
        showTearOffSnapshot("AAAA", onShown);
        expect(el.querySelector("img")).toBeNull();
        expect(onShown).toHaveBeenCalledOnce();
    });

    it("tells the host once the picture is decoded, even if decoding fails", async () => {
        const { showTearOffSnapshot } = await import("./startup-splash");
        mountSplash();
        Object.defineProperty(HTMLImageElement.prototype, "decode", {
            configurable: true,
            value: () => Promise.reject(new Error("bad jpeg")),
        });
        try {
            const onShown = vi.fn();
            showTearOffSnapshot("AAAA", onShown);
            await vi.waitFor(() => expect(onShown).toHaveBeenCalledOnce());
        } finally {
            delete (HTMLImageElement.prototype as { decode?: unknown }).decode;
        }
    });

    it("a press anywhere on the torn-off picture asks to move the window", async () => {
        const { showTearOffSnapshot } = await import("./startup-splash");
        const el = mountSplash();
        const onPress = vi.fn();
        showTearOffSnapshot("AAAA", undefined, onPress);
        const press = new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0 });
        el.querySelector("img")!.dispatchEvent(press);
        expect(onPress).toHaveBeenCalledOnce();
        // No native drag of the image itself.
        expect(press.defaultPrevented).toBe(true);
        el.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 2 }));
        expect(onPress).toHaveBeenCalledOnce();
    });
});
