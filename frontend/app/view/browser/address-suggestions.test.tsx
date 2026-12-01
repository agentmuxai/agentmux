// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The address bar's suggestion list mounts in the task that brought the matches, while the person is typing. Nothing
// in that task may ask the browser where the list is: that read lays the whole page out before the key's frame. The
// list's hole over the page is cut from the rect the frame's own layout produced (the ResizeObserver's first answer).

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

vi.mock("@/app/platform/ipc", () => ({ invokeCommand: vi.fn(() => Promise.resolve()) }));
vi.mock("@/store/global", () => ({ getSettingsKeyAtom: () => () => undefined }));

import { __overlayRectCount } from "@/app/platform/pane-overlay";
import { AddressSuggestions, suggestionIcon } from "./address-suggestions";

const match = (contents: string, type = "history-url"): BrowserAutocompleteMatch =>
    ({ contents, description: `${contents} page`, url: `https://${contents}/`, type }) as BrowserAutocompleteMatch;

/** The observers the list made, so a test can give them the answer the browser gives after the frame's layout. */
let observers: { cb: () => void; observed: Element[] }[] = [];
let rectReads = 0;
let realRect: typeof HTMLElement.prototype.getBoundingClientRect;

beforeEach(() => {
    observers = [];
    rectReads = 0;
    vi.stubGlobal(
        "ResizeObserver",
        class {
            entry: { cb: () => void; observed: Element[] };
            constructor(cb: () => void) {
                this.entry = { cb, observed: [] };
                observers.push(this.entry);
            }
            observe(el: Element) {
                this.entry.observed.push(el);
            }
            disconnect() {
                this.entry.observed = [];
            }
            unobserve() {}
        }
    );
    realRect = HTMLElement.prototype.getBoundingClientRect;
    HTMLElement.prototype.getBoundingClientRect = function () {
        rectReads++;
        return { left: 40, top: 60, width: 300, height: 120, x: 40, y: 60, right: 340, bottom: 180, toJSON: () => ({}) } as DOMRect;
    };
});

afterEach(() => {
    cleanup();
    HTMLElement.prototype.getBoundingClientRect = realRect;
    vi.unstubAllGlobals();
});

/** The browser's first answer to each observer of the list, which comes after the layout of the frame that shows it. */
function layoutDone(list: Element): void {
    for (const o of observers) if (o.observed.includes(list)) o.cb();
}

describe("the address bar's suggestion list", () => {
    test("reads no layout in the task that mounts it; its hole is cut from the frame's own layout", () => {
        const before = __overlayRectCount();
        const { container } = render(() => (
            <AddressSuggestions matches={[match("example.com"), match("example.org")]} selected={0} onChoose={() => {}} />
        ));
        const list = container.querySelector(".browser-address-suggestions");
        expect(list).not.toBeNull();
        expect(container.querySelectorAll('[role="option"]')).toHaveLength(2);
        // Mounted, and nothing asked the browser for a rect.
        expect(rectReads).toBe(0);
        expect(__overlayRectCount()).toBe(before);

        layoutDone(list!);
        // The hole is there, from one read that found the layout already done.
        expect(rectReads).toBe(1);
        expect(__overlayRectCount()).toBe(before + 1);
    });

    test("its hole goes with the list", () => {
        const before = __overlayRectCount();
        const { container, unmount } = render(() => <AddressSuggestions matches={[match("example.com")]} selected={0} onChoose={() => {}} />);
        layoutDone(container.querySelector(".browser-address-suggestions")!);
        expect(__overlayRectCount()).toBe(before + 1);
        unmount();
        expect(__overlayRectCount()).toBe(before);
    });

    test("without a ResizeObserver the hole is still cut, at the mount", () => {
        vi.stubGlobal("ResizeObserver", undefined);
        const before = __overlayRectCount();
        render(() => <AddressSuggestions matches={[match("example.com")]} selected={0} onChoose={() => {}} />);
        expect(__overlayRectCount()).toBe(before + 1);
    });

    test("marks the keyboard's row and gives each kind of match its icon", () => {
        const { container } = render(() => (
            <AddressSuggestions matches={[match("a.example"), match("b.example", "search-what-you-typed")]} selected={1} onChoose={() => {}} />
        ));
        const rows = container.querySelectorAll('[role="option"]');
        expect(rows[0].getAttribute("aria-selected")).toBe("false");
        expect(rows[1].getAttribute("aria-selected")).toBe("true");
        expect(suggestionIcon("search-what-you-typed")).toBe("magnifying-glass");
        expect(suggestionIcon("history-url")).toBe("clock-rotate-left");
        expect(suggestionIcon("bookmark-title")).toBe("bookmark");
        expect(suggestionIcon("navsuggest")).toBe("globe");
    });
});
