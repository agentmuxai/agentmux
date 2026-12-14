// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The reveal's fresh-frame request (task #49764): what it reports back decides whether the cover may fade. No
 * browser pane under the cover answers `null`; a pane that painted answers `true`; panes that answered but had no
 * frame before the cap answer `false`, so the reveal can hold the cover for one more try instead of fading over
 * an empty placeholder.
 */

import { afterEach, describe, expect, it, vi } from "vitest";

import { WpsDomEvent } from "@/app/store/mps-events";
import { refreshPaneFreezeFrames } from "./pane-freeze-refresh";

/** A pane's answer to the refresh, registered on the window the way use-freeze-frame.ts answers it. */
function answering(...answers: (() => Promise<boolean>)[]): () => void {
    const handler = (e: Event) => {
        const wait = (e as CustomEvent<{ wait?: (p: Promise<boolean>) => void }>).detail?.wait;
        for (const answer of answers) wait?.(answer());
    };
    window.addEventListener(WpsDomEvent.PaneFreezeRefresh, handler);
    return () => window.removeEventListener(WpsDomEvent.PaneFreezeRefresh, handler);
}

afterEach(() => {
    vi.useRealTimers();
});

describe("refreshPaneFreezeFrames", () => {
    it("answers null at once when no browser pane is under the cover", async () => {
        await expect(refreshPaneFreezeFrames()).resolves.toBeNull();
    });

    it("answers true when a pane painted a fresh frame", async () => {
        const off = answering(() => Promise.resolve(true));
        await expect(refreshPaneFreezeFrames()).resolves.toBe(true);
        off();
    });

    it("answers true when one of several panes painted, even if another did not", async () => {
        const off = answering(
            () => Promise.resolve(false),
            () => Promise.resolve(true)
        );
        await expect(refreshPaneFreezeFrames()).resolves.toBe(true);
        off();
    });

    it("answers false when the panes answered but none painted", async () => {
        const off = answering(() => Promise.resolve(false));
        await expect(refreshPaneFreezeFrames()).resolves.toBe(false);
        off();
    });

    it("answers false at the cap when a pane's frame is slower than its wait", async () => {
        vi.useFakeTimers();
        const off = answering(() => new Promise<boolean>((resolve) => setTimeout(() => resolve(true), 100)));
        const done = refreshPaneFreezeFrames(50);
        let answer: boolean | null | "waiting" = "waiting";
        void done.then((v) => (answer = v));
        await vi.advanceTimersByTimeAsync(40);
        expect(answer).toBe("waiting");
        await vi.advanceTimersByTimeAsync(20);
        expect(answer).toBe(false);
        off();
    });
});
