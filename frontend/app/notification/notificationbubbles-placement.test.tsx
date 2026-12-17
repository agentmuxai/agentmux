// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The toast stack keeps clear of a block marked data-toast-avoid, including when that block only
// resizes (a composer's textarea growing as you type changes no DOM node).

import { setNotifications } from "@/app/store/flash-notifications";
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NotificationBubbles } from "./notificationbubbles";
import { naturalHeight } from "./use-toast-placement";

let resizeCallbacks: Array<() => void> = [];
let observed: Element[] = [];
class FakeResizeObserver {
    constructor(cb: () => void) {
        resizeCallbacks.push(cb);
    }
    observe(el: Element) {
        observed.push(el);
    }
    unobserve(el: Element) {
        observed = observed.filter((e) => e !== el);
    }
    disconnect() {
        observed = [];
    }
}

const box = (top: number) => ({ left: 600, top, right: 1000, bottom: 760, width: 400, height: 760 - top, x: 600, y: top, toJSON: () => ({}) });

beforeEach(() => {
    vi.useFakeTimers();
    resizeCallbacks = [];
    observed = [];
    vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    Object.defineProperty(window, "innerWidth", { value: 1024, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 768, configurable: true });
});

afterEach(() => {
    cleanup();
    setNotifications([]);
    document.body.innerHTML = "";
    vi.unstubAllGlobals();
    vi.useRealTimers();
});

const stackBottom = () => (document.querySelector(".notification-bubbles") as HTMLElement).style.bottom;

describe("NotificationBubbles placement", () => {
    it("sits above a marked block, follows the block when it only resizes, and returns when it goes", () => {
        const block = document.createElement("div");
        block.setAttribute("data-toast-avoid", "");
        let top = 700;
        block.getBoundingClientRect = () => box(top) as DOMRect;
        document.body.appendChild(block);

        setNotifications([{ id: "t", icon: "bell", title: "t", message: "", timestamp: "" }]);
        render(() => <NotificationBubbles />);
        vi.advanceTimersByTime(50); // the first placement (a frame)
        // The stack has no size in jsdom: its bottom edge goes 8 px above the block's top (700).
        expect(stackBottom()).toBe("76px");
        expect(observed).toContain(block);

        // The block grows upward with no DOM mutation: only its ResizeObserver says so.
        top = 650;
        resizeCallbacks.forEach((cb) => cb());
        vi.advanceTimersByTime(250);
        expect(stackBottom()).toBe("126px");

        // The block is removed: the stack goes back to its usual place.
        block.remove();
        window.dispatchEvent(new Event("resize"));
        vi.advanceTimersByTime(250);
        expect(stackBottom()).toBe("34px");
        expect(observed).not.toContain(block);
    });
});

describe("NotificationBubbles placement and blocks that are not shown", () => {
    /** A marked block under where the stack sits, inside `tab`: a window tab's container. */
    const blockIn = (tab: HTMLElement) => {
        const block = document.createElement("div");
        block.setAttribute("data-toast-avoid", "");
        block.getBoundingClientRect = () => box(700) as DOMRect;
        tab.appendChild(block);
        return block;
    };

    /** After a `style` change: the mutation observer's turn (a microtask), then the wait before the next measure. */
    const settle = async () => {
        await Promise.resolve();
        await Promise.resolve();
        vi.advanceTimersByTime(250);
    };

    it("stays where toasts belong when the marked block is in a tab that is kept laid out and hidden", async () => {
        // A window tab that is not the displayed one: laid out, with `visibility: hidden` (window-tab-visibility.ts).
        const hiddenTab = document.createElement("div");
        hiddenTab.style.visibility = "hidden";
        document.body.appendChild(hiddenTab);
        const block = blockIn(hiddenTab);

        setNotifications([{ id: "t", icon: "bell", title: "t", message: "", timestamp: "" }]);
        render(() => <NotificationBubbles />);
        vi.advanceTimersByTime(50);
        expect(stackBottom()).toBe("34px");
        // Not shown, so not watched for resizing either.
        expect(observed).not.toContain(block);

        // The tab comes to the front: its block is in the way now, and the stack clears it.
        hiddenTab.style.visibility = "";
        await settle();
        expect(stackBottom()).toBe("76px");
        expect(observed).toContain(block);

        // And goes back when the tab is hidden again.
        hiddenTab.style.visibility = "hidden";
        await settle();
        expect(stackBottom()).toBe("34px");
    });

    it("asks the browser whether the block is shown, which also covers a subtree the tab skips rendering", () => {
        const tab = document.createElement("div");
        document.body.appendChild(tab);
        const block = blockIn(tab);
        // `content-visibility: hidden` on a tab that is leaving: the browser reports the block as not shown.
        const checkVisibility = vi.fn(() => false);
        (block as unknown as { checkVisibility: typeof checkVisibility }).checkVisibility = checkVisibility;

        setNotifications([{ id: "t", icon: "bell", title: "t", message: "", timestamp: "" }]);
        render(() => <NotificationBubbles />);
        vi.advanceTimersByTime(50);
        expect(checkVisibility).toHaveBeenCalledWith(expect.objectContaining({ checkVisibilityCSS: true, checkOpacity: true }));
        expect(stackBottom()).toBe("34px");
    });
});

describe("NotificationBubbles over a native browser pane", () => {
    it("registers its stack as an overlay while a toast shows, and not when none does", () => {
        render(() => <NotificationBubbles />);
        expect(document.querySelector(".notification-bubbles")).toBeNull();
        expect(document.querySelector("[data-pane-overlay]")).toBeNull();
        setNotifications([{ id: "t", icon: "bell", title: "t", message: "", timestamp: "" }]);
        vi.advanceTimersByTime(50);
        const stack = document.querySelector(".notification-bubbles") as HTMLElement;
        expect(stack.hasAttribute("data-pane-overlay")).toBe(true);
        setNotifications([]);
        vi.advanceTimersByTime(50);
        expect(document.querySelector("[data-pane-overlay]")).toBeNull();
    });
});

describe("the stack's measured height", () => {
    it("is read with the cap placement put on it lifted, and the cap is put back", () => {
        // A stack shortened to fit above the status bar reports its shortened height; placed from that, the next
        // measure would lift the cap and the stack would grow back, and the two would alternate.
        const stack = document.createElement("div");
        stack.style.maxHeight = "192px";
        Object.defineProperty(stack, "offsetHeight", { get: () => (stack.style.maxHeight === "none" ? 400 : 192) });
        expect(naturalHeight(stack)).toBe(400);
        expect(stack.style.maxHeight).toBe("192px");
    });

    it("lifts the stylesheet cap too, and leaves no inline max-height behind", () => {
        const stack = document.createElement("div");
        Object.defineProperty(stack, "offsetHeight", { get: () => (stack.style.maxHeight === "none" ? 400 : 180) });
        expect(naturalHeight(stack)).toBe(400);
        expect(stack.style.maxHeight).toBe("");
    });

    it("keeps the shell's scroll position: with the cap lifted a browser clamps it to 0", () => {
        const stack = document.createElement("div");
        stack.style.maxHeight = "192px";
        // A shell that can only scroll while capped, as a real one does.
        let scrollTop = 120;
        Object.defineProperty(stack, "scrollTop", {
            get: () => (stack.style.maxHeight === "none" ? 0 : scrollTop),
            set: (v: number) => {
                if (stack.style.maxHeight !== "none") scrollTop = v;
            },
        });
        Object.defineProperty(stack, "offsetHeight", { get: () => (stack.style.maxHeight === "none" ? 400 : 192) });
        naturalHeight(stack);
        expect(stack.scrollTop).toBe(120);
    });
});
