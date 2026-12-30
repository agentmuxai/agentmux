// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The frontend's view of the window's input owner
// (SPEC_BROWSER_PANE_INPUT_OWNER_2026_10_15.md §3.6): while a browser pane has
// the keyboard the page's document isn't focused, yet the user is in this window.

import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
    listeners: new Map<string, (payload: unknown) => void>(),
    state: null as InputOwnerReport | null,
    reclaimWindowFocus: vi.fn((_windowLabel: string) => Promise.resolve()),
}));
// The hole a menu cuts through the page (pane-overlay.ts).
vi.mock("@/util/app-api", () => ({ getApi: () => ({ browserPanes: { setOverlayClip: () => Promise.resolve() } }) }));
vi.mock("@/app/store/global", () => ({
    getApi: () => ({
        listen: (event: string, cb: (payload: unknown) => void) => {
            host.listeners.set(event, cb);
            return Promise.resolve(() => {});
        },
        inputOwnerState: () => Promise.resolve(host.state),
        reclaimWindowFocus: host.reclaimWindowFocus,
    }),
}));

import {
    inputOwnerReport,
    onInputOwnerChange,
    paneHasTheKeys,
    registerInputOwnerTracking,
    userInThisWindow,
} from "./input-owner";
import { onPaneOverlayReleased, registerPaneOverlay, type PaneOverlayHandle } from "@/app/platform/pane-overlay";
import { menuAtOpening } from "@/app/util/menu-at-open";
import { __resetPaneRectRegistry, registerPaneRect } from "@/app/platform/pane-rect-registry";

let n = 0;
const report = (r: Partial<InputOwnerReport>) =>
    host.listeners.get("input-owner-changed")!({ active: true, keys: "app", block_id: null, n: ++n, ...r });

describe("input owner (frontend)", () => {
    let documentFocused = false;
    beforeEach(() => {
        documentFocused = false;
        vi.spyOn(document, "hasFocus").mockImplementation(() => documentFocused);
        host.state = null;
        registerInputOwnerTracking();
    });
    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("the user is in the window while its page has focus", () => {
        documentFocused = true;
        report({ active: false, keys: null });
        expect(userInThisWindow()).toBe(true);
    });

    it("the user is in the window while one of its browser panes has the keys", () => {
        report({ keys: "pane", block_id: "b1" });
        expect(paneHasTheKeys()).toBe(true);
        expect(userInThisWindow()).toBe(true);
    });

    it("not while the window is inactive, even if a pane had the keys last", () => {
        report({ active: false, keys: "pane", block_id: "b1" });
        expect(userInThisWindow()).toBe(false);
    });

    it("not while the keys are elsewhere and the page isn't focused", () => {
        report({ keys: "elsewhere" });
        expect(userInThisWindow()).toBe(false);
        report({ keys: "app" });
        expect(userInThisWindow()).toBe(false);
    });

    it("tells its listeners about each report", () => {
        const seen: (string | null | undefined)[] = [];
        const off = onInputOwnerChange(() => seen.push(inputOwnerReport()?.keys));
        report({ keys: "pane", block_id: "b1" });
        report({ keys: "app" });
        off();
        report({ keys: "pane", block_id: "b2" });
        expect(seen).toEqual(["pane", "app"]);
    });

    it("a report that arrives after a newer one is dropped", () => {
        report({ keys: "pane", block_id: "b1", n: 1000 });
        report({ keys: "app", n: 999 });
        expect(inputOwnerReport()?.keys).toBe("pane");
        report({ keys: "app", n: 1001 });
        expect(inputOwnerReport()?.keys).toBe("app");
        n = 1001;
    });
});

// Escape and the arrows are for a menu that is open over a page, and it only hears them while the app has the
// keyboard. Opening the menu does not move the keyboard on every platform.
describe("a menu opened over the page that has the keyboard", () => {
    const open: PaneOverlayHandle[] = [];
    const over = { left: 250, top: 150 };
    const beside = { left: 0, top: 0 };
    const show = (at: { left: number; top: number }, opts?: { keys?: boolean; passive?: boolean }) => {
        const el = document.createElement("div");
        const place = { ...at };
        el.getBoundingClientRect = () => new DOMRect(place.left, place.top, 100, 50);
        document.body.appendChild(el);
        const handle = registerPaneOverlay(el, opts);
        open.push(handle);
        return { place, handle };
    };
    // A press by hand is a trusted event, which a test can't dispatch: call what listens for one.
    let onPointerDown: (e: { isTrusted: boolean }) => void;
    const press = () => onPointerDown({ isTrusted: true });
    const asked = () => host.reclaimWindowFocus.mock.calls.length > 0;

    // One clock for the group: a press of the test before is a minute old, not in the future.
    beforeAll(() => {
        vi.useFakeTimers();
        const listen = vi.spyOn(document, "addEventListener");
        registerInputOwnerTracking();
        onPointerDown = listen.mock.calls.find(([type]) => type === "pointerdown")![1] as typeof onPointerDown;
        listen.mockRestore();
    });
    afterAll(() => {
        vi.useRealTimers();
    });
    beforeEach(() => {
        vi.advanceTimersByTime(60_000);
        registerPaneRect("page", { x: 200, y: 100, w: 400, h: 300 });
        report({ keys: "pane", block_id: "page" });
        host.reclaimWindowFocus.mockClear();
    });
    afterEach(() => {
        for (const h of open.splice(0)) h.release();
        __resetPaneRectRegistry();
        document.body.innerHTML = "";
    });

    it("gets the keyboard when a press opened it", () => {
        press();
        show(over, { keys: true });
        expect(host.reclaimWindowFocus).toHaveBeenCalledWith("main");
    });

    it("gets it once it is moved into place over the page", () => {
        press();
        const menu = show(beside, { keys: true });
        vi.advanceTimersByTime(50);
        expect(asked()).toBe(false);
        Object.assign(menu.place, over);
        menu.handle.update();
        expect(asked()).toBe(true);
    });

    it("gets it when a right click in the page opened it", () => {
        show(over, { keys: true });
        host.listeners.get("browser-pane-context-menu")!({});
        vi.advanceTimersByTime(1);
        expect(asked()).toBe(true);
    });

    it("leaves the page its keyboard when the pointer only passed over its button, until it is pressed", () => {
        show(over, { keys: true });
        vi.advanceTimersByTime(5000);
        expect(asked()).toBe(false);
        press();
        vi.advanceTimersByTime(1);
        expect(asked()).toBe(true);
    });

    // browser-pane-outside-click-bridge.ts repeats a click in a page in this document, to close open menus.
    it("a click in the page is no press for a menu that the pointer opens right after it", () => {
        document.body.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
        show(over, { keys: true });
        vi.advanceTimersByTime(1);
        expect(asked()).toBe(false);
    });

    it("leaves it with a page it is not over", () => {
        press();
        show(beside, { keys: true });
        vi.advanceTimersByTime(1);
        expect(asked()).toBe(false);
    });

    it("a pane's menu takes the keyboard from a page it is not over, and the selection gets it when it closes", () => {
        const released = vi.fn();
        const stop = onPaneOverlayReleased(released);
        const close = menuAtOpening()!;
        expect(host.reclaimWindowFocus).toHaveBeenCalledWith("main");
        report({ keys: "app" });
        close(false);
        vi.advanceTimersByTime(50);
        expect(released).toHaveBeenCalledTimes(1);
        stop();
    });

    // As focusManager.ts does: the selection gets the keyboard when nothing has the caret.
    const handedBack = (): { count: () => number; stop: () => void } => {
        let count = 0;
        const stop = onPaneOverlayReleased(() => {
            if (document.activeElement === document.body) count++;
        });
        return { count: () => count, stop };
    };

    it("a picked row that opens something a frame later keeps the keyboard, the menu over the page too", () => {
        const back = handedBack();
        const field = document.body.appendChild(document.createElement("input"));
        const menu = show(over, { keys: true });
        const close = menuAtOpening()!;
        menu.handle.release();
        close(true);
        requestAnimationFrame(() => field.focus());
        vi.advanceTimersByTime(2000);
        expect(document.activeElement).toBe(field);
        expect(back.count()).toBe(0);
        back.stop();
    });

    it("a picked row that opens nothing gives the keyboard back a moment later", () => {
        const back = handedBack();
        menuAtOpening()!(true);
        vi.advanceTimersByTime(100);
        expect(back.count()).toBe(0);
        vi.advanceTimersByTime(600);
        expect(back.count()).toBe(1);
        back.stop();
    });

    it("a menu opened in another's place takes the keyboard over, though the app is said to have it by then", () => {
        const first = menuAtOpening()!;
        report({ keys: "app" });
        const second = menuAtOpening();
        expect(second).not.toBeNull();
        first(false);
        second!(false);
        vi.advanceTimersByTime(2000);
        expect(menuAtOpening()).toBeNull();
    });

    it("a replaced menu gives nothing back while the one in its place is open, not even for its hole over the page", () => {
        const back = handedBack();
        const hole = show(over, { keys: true });
        const first = menuAtOpening()!;
        report({ keys: "app" });
        const second = menuAtOpening()!;
        hole.handle.release();
        first(false);
        vi.advanceTimersByTime(2000);
        expect(back.count()).toBe(0);
        second(false);
        vi.advanceTimersByTime(50);
        expect(back.count()).toBe(1);
        back.stop();
    });

    // A right click beside an open menu: the press closes it, and only then does the next one open.
    it.each([
        ["before the give-back is sent", 0],
        ["after it is sent, the host not yet saying the page has the keys", 100],
    ])("a menu opened just after a press closed the one before takes over, %s", (_when, later) => {
        const back = handedBack();
        const first = menuAtOpening()!;
        report({ keys: "app" });
        first(false);
        vi.advanceTimersByTime(later);
        const sent = back.count();
        host.reclaimWindowFocus.mockClear();
        const second = menuAtOpening();
        expect(second).not.toBeNull();
        expect(host.reclaimWindowFocus).toHaveBeenCalledWith("main");
        vi.advanceTimersByTime(2000);
        expect(back.count()).toBe(sent);
        second!(false);
        vi.advanceTimersByTime(50);
        expect(back.count()).toBe(sent + 1);
        back.stop();
    });

    it("a picked row's late give-back does not take the keyboard from a menu opened since", () => {
        const back = handedBack();
        const first = menuAtOpening()!;
        report({ keys: "app" });
        first(true);
        vi.advanceTimersByTime(100);
        const second = menuAtOpening();
        expect(second).not.toBeNull();
        vi.advanceTimersByTime(2000);
        expect(back.count()).toBe(0);
        second!(false);
        vi.advanceTimersByTime(50);
        expect(back.count()).toBe(1);
        back.stop();
    });

    it("a menu opened well after the last one closed, the app holding the keys, takes nothing", () => {
        const first = menuAtOpening()!;
        report({ keys: "app" });
        first(false);
        vi.advanceTimersByTime(2000);
        expect(menuAtOpening()).toBeNull();
    });

    it("a tooltip or a toast over the page leaves the page its keyboard", () => {
        press();
        show(over);
        show(over, { passive: true });
        vi.advanceTimersByTime(1);
        expect(asked()).toBe(false);
    });

    it("nothing is asked when the app has the keyboard, or the person is in another window", () => {
        press();
        report({ keys: "app" });
        show(over, { keys: true });
        report({ active: false, keys: "pane", block_id: "page" });
        show(over, { keys: true });
        vi.advanceTimersByTime(1);
        expect(asked()).toBe(false);
    });
});
