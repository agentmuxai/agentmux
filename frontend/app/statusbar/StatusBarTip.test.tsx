// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * StatusBarTip — the delegated `[data-tip]` hover balloon.
 *
 * These cover the disposal race that made a leaked `autoUpdate` throw
 * `Cannot read properties of null (reading 'getBoundingClientRect')` on
 * every subsequent scroll/resize. `TipBalloon` starts floating-ui's
 * `autoUpdate` from inside a `requestAnimationFrame`, so a tip that is
 * dismissed before that frame runs disposes the component while
 * `cleanupAutoUpdate` is still null — cleanup has nothing to cancel, the
 * frame then starts an observer nothing owns, and its anchor accessor
 * reads a `props.target` that is now null.
 *
 * Observed live: ~500 throws/second for ten seconds (2026-09-22 09:15Z,
 * a fast cursor sweep across the status bar), 4,718 in that hour.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { autoUpdate } from "@floating-ui/dom";
import { StatusBarTip } from "./StatusBarTip";
import { setOpenMenuAt } from "@/app/util/menu-at-open";

vi.mock("@floating-ui/dom", () => ({
    autoUpdate: vi.fn(() => vi.fn()),
}));

vi.mock("@/app/platform/pane-overlay", () => ({
    useHiddenTabMarker: () => () => undefined,
    usePaneOverlay: vi.fn(),
}));

vi.mock("@/app/util/menu-position", () => ({
    computeMenuPosition: vi.fn(() =>
        Promise.resolve({ style: { position: "fixed", left: "0px", top: "0px" } }),
    ),
}));

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

/** Hand-driven rAF so the "dismissed before the frame ran" window is
 *  reachable deterministically, and so `cancelAnimationFrame` is observable. */
let pendingFrames: Array<{ id: number; cb: FrameRequestCallback }> = [];
let nextFrameId = 1;
const flushFrames = (): void => {
    const due = pendingFrames;
    pendingFrames = [];
    for (const frame of due) frame.cb(0);
};

function mountTip(): HTMLElement {
    const { container } = render(() => (
        <>
            <div class="status-bar">
                <button type="button" data-tip="Disk usage">
                    disk
                </button>
            </div>
            <StatusBarTip />
        </>
    ));
    return container.querySelector<HTMLElement>("[data-tip]")!;
}

describe("StatusBarTip", () => {
    beforeEach(() => {
        pendingFrames = [];
        nextFrameId = 1;
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
            const id = nextFrameId++;
            pendingFrames.push({ id, cb });
            return id;
        });
        vi.stubGlobal("cancelAnimationFrame", (id: number) => {
            pendingFrames = pendingFrames.filter((frame) => frame.id !== id);
        });
    });

    afterEach(() => {
        cleanup();
        vi.unstubAllGlobals();
        vi.mocked(autoUpdate).mockClear();
    });

    it("is drawn in the shared tooltip panel, so it wraps at the same width as every tooltip", async () => {
        const anchor = mountTip();
        fireEvent.mouseOver(anchor);
        await tick();
        expect(document.querySelector(".status-bar-tip-balloon")?.classList.contains("tip-panel")).toBe(true);
    });

    it("starts autoUpdate once the balloon's frame runs", async () => {
        const anchor = mountTip();
        fireEvent.mouseOver(anchor);
        await tick();
        expect(autoUpdate).not.toHaveBeenCalled(); // still waiting on the frame
        flushFrames();
        expect(autoUpdate).toHaveBeenCalledTimes(1);
    });

    it("stops autoUpdate when the tip is dismissed", async () => {
        const stop = vi.fn();
        vi.mocked(autoUpdate).mockReturnValueOnce(stop);
        const anchor = mountTip();
        fireEvent.mouseOver(anchor);
        await tick();
        flushFrames();
        expect(autoUpdate).toHaveBeenCalledTimes(1);

        fireEvent.mouseOut(anchor, { relatedTarget: document.body });
        await tick();
        expect(stop).toHaveBeenCalledTimes(1);
    });

    it("ends the tip on a click on its item, so a popover the click opens is not under it", async () => {
        const stop = vi.fn();
        vi.mocked(autoUpdate).mockReturnValueOnce(stop);
        const anchor = mountTip();
        fireEvent.mouseOver(anchor);
        await tick();
        flushFrames();
        fireEvent.click(anchor);
        await tick();
        expect(stop).toHaveBeenCalledTimes(1);
        // The pointer is still on the item: moving inside it does not bring the tip back.
        fireEvent.mouseOver(anchor);
        await tick();
        flushFrames();
        expect(autoUpdate).toHaveBeenCalledTimes(2);
    });

    it("goes when a menu opens, and stays away until the pointer has left the item", async () => {
        const anchor = mountTip();
        const inner = anchor.appendChild(document.createElement("i"));
        const shown = () => document.querySelector(".status-bar-tip-balloon") !== null;
        fireEvent.mouseOver(anchor);
        await tick();
        expect(shown()).toBe(true);
        setOpenMenuAt(() => {});
        expect(shown()).toBe(false);
        fireEvent.mouseOver(inner);
        expect(shown()).toBe(false);
        setOpenMenuAt(null);
        fireEvent.mouseOver(inner);
        expect(shown()).toBe(false);
        fireEvent.mouseOut(anchor, { relatedTarget: document.body });
        fireEvent.mouseOver(anchor);
        await tick();
        expect(shown()).toBe(true);
    });

    it("does not show while a menu is open", async () => {
        const anchor = mountTip();
        setOpenMenuAt(() => {});
        fireEvent.mouseOver(anchor);
        await tick();
        expect(document.querySelector(".status-bar-tip-balloon")).toBeNull();
        setOpenMenuAt(null);
    });

    // The regression. Dismissing inside the same frame the balloon mounted in
    // left `cleanupAutoUpdate` null at disposal, so the pending frame went on
    // to start an observer with no owner left to stop it. Every later
    // scroll/resize then called back into a disposed component.
    it("does not start autoUpdate when dismissed before its frame runs", async () => {
        const anchor = mountTip();
        fireEvent.mouseOver(anchor);
        await tick();
        fireEvent.mouseOut(anchor, { relatedTarget: document.body });
        await tick();

        flushFrames(); // the frame queued by the now-disposed balloon

        expect(autoUpdate).not.toHaveBeenCalled();
    });

    // Even a balloon that did start autoUpdate can have an in-flight position
    // update racing disposal. The anchor must stay readable rather than
    // dereferencing a `props.target` that the parent's `<Show>` has nulled.
    it("keeps the anchor readable after the tip is dismissed", async () => {
        const anchor = mountTip();
        anchor.getBoundingClientRect = () => new DOMRect(4, 8, 16, 32);

        fireEvent.mouseOver(anchor);
        await tick();
        flushFrames();

        const reference = vi.mocked(autoUpdate).mock.calls[0]![0] as {
            getBoundingClientRect: () => DOMRect;
        };
        expect(reference.getBoundingClientRect().x).toBe(4);

        fireEvent.mouseOut(anchor, { relatedTarget: document.body });
        await tick();

        expect(() => reference.getBoundingClientRect()).not.toThrow();
    });

    describe("a tip that is left showing", () => {
        const balloon = () => document.querySelector(".status-bar-tip-balloon");
        const shown = async (): Promise<HTMLElement> => {
            const anchor = mountTip();
            fireEvent.mouseOver(anchor);
            await tick();
            flushFrames();
            expect(balloon()?.textContent).toBe("Disk usage");
            return anchor;
        };
        beforeEach(() => {
            vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
        });
        afterEach(() => {
            vi.useRealTimers();
        });

        // The cause of the tooltip that stayed on screen: the item under the pointer was redrawn, the removed element
        // gets no mouseout, and the balloon stayed, measured against an element that was no longer on the page.
        it("goes when its item is taken off the page", async () => {
            const anchor = await shown();
            anchor.remove();
            vi.advanceTimersByTime(300);
            await tick();
            expect(balloon()).toBeNull();
        });

        it("says what its item says now", async () => {
            const anchor = await shown();
            anchor.setAttribute("data-tip", "Disk usage: 91%");
            vi.advanceTimersByTime(300);
            await tick();
            expect(balloon()?.textContent).toBe("Disk usage: 91%");
        });

        it("goes when its item has no tip left", async () => {
            const anchor = await shown();
            anchor.removeAttribute("data-tip");
            vi.advanceTimersByTime(300);
            await tick();
            expect(balloon()).toBeNull();
        });

        it.each([
            ["the window loses focus", () => window.dispatchEvent(new Event("blur"))],
            ["the pointer leaves the window", () => document.documentElement.dispatchEvent(new Event("mouseleave"))],
            ["Escape is pressed", () => fireEvent.keyDown(document.body, { key: "Escape" })],
        ])("goes when %s", async (_what, act) => {
            await shown();
            act();
            await tick();
            expect(balloon()).toBeNull();
        });

        it("stays for other keys", async () => {
            await shown();
            fireEvent.keyDown(document.body, { key: "a" });
            await tick();
            expect(balloon()).not.toBeNull();
        });

        it("stops checking its item once it is gone", async () => {
            const anchor = await shown();
            fireEvent.mouseOut(anchor, { relatedTarget: document.body });
            await tick();
            expect(vi.getTimerCount()).toBe(0);
        });
    });
});
