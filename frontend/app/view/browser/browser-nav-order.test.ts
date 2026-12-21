// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { placeToolbarChildren, TOOLBAR_STACK_BELOW_PX, toolbarOrderBinding, toolbarSlotOrder, watchToolbarOrder } from "./browser-nav-order";

const CLASSES = [
    "browser-nav-group browser-nav-group--nav",
    "browser-nav-group browser-nav-group--bookmarks",
    "browser-nav-break",
    "browser-address-wrap",
    "browser-nav-group browser-nav-group--profile",
];

function grid(): { root: HTMLElement; address: HTMLElement } {
    const root = document.createElement("div");
    let address!: HTMLElement;
    for (const name of CLASSES) {
        const child = document.createElement("div");
        child.className = name;
        if (name === "browser-address-wrap") address = child;
        root.appendChild(child);
    }
    document.body.appendChild(root);
    return { root, address };
}

const names = (root: HTMLElement) => [...root.children].map((child) => child.className.split(" ").pop());

describe("toolbar tab order", () => {
    it("uses the same stack width as the stylesheet", () => {
        const scss = readFileSync(resolve(process.cwd(), "frontend/app/view/browser/browser-view.scss"), "utf8");
        expect(scss).toMatch(new RegExp(`\\$browser-nav-stack-below:\\s*${TOOLBAR_STACK_BELOW_PX}px`));
    });

    it("puts the address field first when wrapped, and Back first when wide, keeping the same nodes", () => {
        const { root, address } = grid();
        address.tabIndex = 0;
        address.focus();
        expect(toolbarSlotOrder(false)).toEqual(["nav", "bookmarks", "break", "address", "profile"]);
        expect(toolbarSlotOrder(true)).toEqual(["address", "bookmarks", "break", "nav", "profile"]);

        placeToolbarChildren(root, true);
        expect(names(root)).toEqual(["browser-address-wrap", "browser-nav-group--bookmarks", "browser-nav-break", "browser-nav-group--nav", "browser-nav-group--profile"]);
        expect(document.activeElement).toBe(address);

        placeToolbarChildren(root, true);
        expect(root.children[0]).toBe(address);

        placeToolbarChildren(root, false);
        expect(names(root)).toEqual(["browser-nav-group--nav", "browser-nav-group--bookmarks", "browser-nav-break", "browser-address-wrap", "browser-nav-group--profile"]);
        expect(document.activeElement).toBe(address);
        root.remove();
    });

    it("reorders around a focused address field, so a completion and the caret survive", () => {
        const { root, address } = grid();
        const input = document.createElement("input");
        address.appendChild(input);
        input.value = "typed.example";
        input.focus();
        input.setSelectionRange(5, 9);
        let blurred = 0;
        let focused = 0;
        // What the address bar's own blur and focus do: drop a showing completion, then select everything.
        input.addEventListener("blur", () => {
            blurred += 1;
            input.value = "https://page.example/";
        });
        input.addEventListener("focus", () => {
            focused += 1;
            input.select();
        });

        placeToolbarChildren(root, true);
        placeToolbarChildren(root, false);
        expect(names(root)[0]).toBe("browser-nav-group--nav");
        expect(blurred).toBe(0);
        expect(focused).toBe(0);
        expect(document.activeElement).toBe(input);
        expect(input.value).toBe("typed.example");
        expect(input.selectionStart).toBe(5);
        expect(input.selectionEnd).toBe(9);
        root.remove();
    });

    it("follows the bar's width, and waits while the bar has no width yet", () => {
        const { root } = grid();
        const bar = document.createElement("div");
        bar.appendChild(root);
        let width = 0;
        Object.defineProperty(bar, "clientWidth", { get: () => width });
        const callbacks: ResizeObserverCallback[] = [];
        const original = window.ResizeObserver;
        window.ResizeObserver = class {
            constructor(callback: ResizeObserverCallback) {
                callbacks.push(callback);
            }
            observe() {}
            disconnect() {}
            unobserve() {}
        } as unknown as typeof ResizeObserver;
        try {
            const stop = watchToolbarOrder(bar, root);
            expect(names(root)[0]).toBe("browser-nav-group--nav");
            width = TOOLBAR_STACK_BELOW_PX - 1;
            callbacks[0]([], {} as ResizeObserver);
            expect(names(root)[0]).toBe("browser-address-wrap");
            width = TOOLBAR_STACK_BELOW_PX;
            callbacks[0]([], {} as ResizeObserver);
            expect(names(root)[0]).toBe("browser-nav-group--nav");
            stop();
        } finally {
            window.ResizeObserver = original;
            root.remove();
        }
    });

    it("starts the watch once the grid is in the bar, and a release before that starts nothing", async () => {
        const { root } = grid();
        const bar = document.createElement("div");
        bar.className = "browser-nav-bar";
        root.replaceWith(bar);
        bar.appendChild(root);
        Object.defineProperty(bar, "clientWidth", { get: () => TOOLBAR_STACK_BELOW_PX - 1 });
        const original = window.ResizeObserver;
        window.ResizeObserver = class {
            observe() {}
            disconnect() {}
            unobserve() {}
        } as unknown as typeof ResizeObserver;
        try {
            const early = toolbarOrderBinding();
            early.bind(root);
            early.release();
            await Promise.resolve();
            expect(names(root)[0]).toBe("browser-nav-group--nav");

            const order = toolbarOrderBinding();
            order.bind(root);
            await Promise.resolve();
            expect(names(root)[0]).toBe("browser-address-wrap");
            order.release();
        } finally {
            window.ResizeObserver = original;
            bar.remove();
        }
    });
});
