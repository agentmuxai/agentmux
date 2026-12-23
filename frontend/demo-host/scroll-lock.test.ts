// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";
import { installScrollLock } from "./scroll-lock";

/** A box with a given amount of content; jsdom lays nothing out, so the sizes are set by hand. */
function box(content: number, scrollTop = 0): HTMLElement {
    const element = document.createElement("div");
    element.style.overflowY = "auto";
    for (const [name, value] of Object.entries({ clientHeight: 100, scrollHeight: content }))
        Object.defineProperty(element, name, { value, configurable: true });
    element.scrollTop = scrollTop;
    document.body.append(element);
    return element;
}

const wheel = (target: Element, deltaY: number): boolean => {
    const event = new WheelEvent("wheel", { deltaY, bubbles: true, cancelable: true });
    target.dispatchEvent(event);
    return event.defaultPrevented;
};

const press = (target: Element, button: number): boolean => {
    const event = new MouseEvent("mousedown", { button, bubbles: true, cancelable: true });
    target.dispatchEvent(event);
    return event.defaultPrevented;
};

describe("the demo's scroll lock", () => {
    let remove = () => {};
    afterEach(() => {
        remove();
        document.body.replaceChildren();
    });

    it("keeps a wheel nothing under the pointer can use", () => {
        remove = installScrollLock();
        expect(wheel(box(100), 120)).toBe(true);
    });

    it("lets a pane scroll, and keeps the wheel once it is at the end", () => {
        remove = installScrollLock();
        const pane = box(400);
        expect(wheel(pane, 120)).toBe(false);
        expect(wheel(pane, -120)).toBe(true);
        pane.scrollTop = 300;
        expect(wheel(pane, 120)).toBe(true);
        expect(wheel(pane, -120)).toBe(false);
    });

    it("stops the middle button's autoscroll only where there is nothing to scroll", () => {
        remove = installScrollLock();
        expect(press(box(100), 1)).toBe(true);
        expect(press(box(400), 1)).toBe(false);
        expect(press(box(100), 0)).toBe(false);
    });
});
