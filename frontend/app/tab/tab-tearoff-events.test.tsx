// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The host's tear-off events act only when the cursor is over this window's tab strip: a hover shows the
 * insertion gap, a release merges the tab, a drop back on the source restores it. Anywhere else in the window
 * they do nothing (the torn-off window stays where it landed).
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    handlers: new Map<string, (payload: unknown) => void>(),
    restore: vi.fn<(...args: unknown[]) => Promise<void>>(async () => {}),
    closeWindow: vi.fn<(...args: unknown[]) => Promise<void>>(async () => {}),
}));

vi.mock("@/store/global", () => ({
    getApi: () => ({
        listen: async (event: string, cb: (payload: unknown) => void) => {
            hub.handlers.set(event, cb);
            return () => hub.handlers.delete(event);
        },
        closeWindowByLabel: hub.closeWindow,
        getWindowLabel: async () => "main",
    }),
}));
vi.mock("../store/services", () => ({ WorkspaceService: { RestoreTornOffTab: hub.restore, MoveTabToWorkspace: vi.fn() } }));
vi.mock("@/util/platformutil", async (importOriginal) => ({
    ...(await importOriginal<Record<string, unknown>>()),
    isWindows: () => false,
}));
vi.mock("@/app/drag/foreign-drop", () => ({ acceptWindowTabsFromOtherWindows: () => () => {} }));

import { insertionPoint, setInsertionPoint, tabWrapperRefs } from "./tabbar-dnd";
import { useTabTearOffEvents } from "./tab-tearoff-events";

const rect = (left: number, right: number, top: number, bottom: number) =>
    ({ left, right, top, bottom, x: left, y: top, width: right - left, height: bottom - top, toJSON: () => {} }) as DOMRect;

function fakeTab(left: number, right: number): HTMLDivElement {
    const el = document.createElement("div");
    el.getBoundingClientRect = () => rect(left, right, 0, 30);
    return el;
}

/** The strip is y 0 to 30; `tab-a` is x 0 to 100 and `tab-b` x 100 to 200. */
async function mount(strip: "there" | "gone" = "there") {
    tabWrapperRefs.set("tab-a", fakeTab(0, 100));
    tabWrapperRefs.set("tab-b", fakeTab(100, 200));
    const el = document.createElement("div");
    el.getBoundingClientRect = () => rect(0, 500, 0, 30);
    render(() => {
        useTabTearOffEvents(
            () => ({ oid: "ws-1" }) as Workspace,
            () => (strip === "there" ? el : undefined) as HTMLDivElement,
            () => ["tab-a", "tab-b"]
        );
        return <div />;
    });
    await vi.waitFor(() => expect(hub.handlers.has("tearoff:cancel-back")).toBe(true));
    return (event: string, payload: unknown) => hub.handlers.get(event)!(payload);
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const ON_STRIP = 15;
const BELOW_STRIP = 200;

beforeEach(() => {
    hub.handlers.clear();
    hub.restore.mockClear();
    hub.closeWindow.mockClear();
    tabWrapperRefs.clear();
    setInsertionPoint(null);
});
afterEach(() => cleanup());

describe("tearoff:hover-changed", () => {
    it("shows the gap under the cursor while it is over the strip", async () => {
        const fire = await mount();
        fire("tearoff:hover-changed", { cursorX: 30, cursorY: ON_STRIP });
        expect(insertionPoint()).toEqual({ beforeTabId: null, afterTabId: "tab-a" });
        fire("tearoff:hover-changed", { cursorX: 120, cursorY: ON_STRIP });
        expect(insertionPoint()).toEqual({ beforeTabId: "tab-a", afterTabId: "tab-b" });
    });

    it("counts the strip's own top and bottom edge as on it", async () => {
        const fire = await mount();
        for (const cursorY of [0, 30]) {
            setInsertionPoint(null);
            fire("tearoff:hover-changed", { cursorX: 30, cursorY });
            expect(insertionPoint()).not.toBeNull();
        }
    });

    it("drops the gap when the cursor is over the window's body, or there is no strip", async () => {
        const fire = await mount();
        fire("tearoff:hover-changed", { cursorX: 30, cursorY: ON_STRIP });
        fire("tearoff:hover-changed", { cursorX: 30, cursorY: BELOW_STRIP });
        expect(insertionPoint()).toBeNull();
        cleanup();
        const bare = await mount("gone");
        setInsertionPoint({ beforeTabId: null, afterTabId: "tab-a" });
        bare("tearoff:hover-changed", { cursorX: 30, cursorY: ON_STRIP });
        expect(insertionPoint()).toBeNull();
    });
});

describe("tearoff:merge", () => {
    const payload = { tabId: "t9", fromWsId: "ws-from", draggedWindowLabel: "window-dragged", cursorX: 120 };

    it("moves the tab in at the gap under the cursor and closes the dragged window, for a release on the strip", async () => {
        const fire = await mount();
        fire("tearoff:merge", { ...payload, cursorY: ON_STRIP });
        await vi.waitFor(() => expect(hub.closeWindow).toHaveBeenCalledWith("window-dragged"));
        expect(hub.restore).toHaveBeenCalledWith("t9", "ws-from", "ws-1", 1);
    });

    it("leaves the dragged window alone for a release over the body, or with no strip", async () => {
        const fire = await mount();
        fire("tearoff:merge", { ...payload, cursorY: BELOW_STRIP });
        await settle();
        cleanup();
        const bare = await mount("gone");
        bare("tearoff:merge", { ...payload, cursorY: ON_STRIP });
        await settle();
        expect(hub.restore).not.toHaveBeenCalled();
        expect(hub.closeWindow).not.toHaveBeenCalled();
    });
});

describe("tearoff:cancel-back", () => {
    const payload = { tabId: "t9", fromWsId: "ws-torn", originalSourceWsId: "ws-origin", draggedWindowLabel: "window-dragged", originalIndex: 2, wasPinned: false };

    it("puts the tab back for a drop on the source's strip", async () => {
        const fire = await mount();
        fire("tearoff:cancel-back", { ...payload, reason: "drop-on-source", cursorX: 30, cursorY: ON_STRIP });
        await vi.waitFor(() => expect(hub.closeWindow).toHaveBeenCalledWith("window-dragged"));
        expect(hub.restore).toHaveBeenCalledWith("t9", "ws-torn", "ws-origin", 2, false);
    });

    it("leaves it torn off for a drop on the source's body, or with no strip", async () => {
        const fire = await mount();
        fire("tearoff:cancel-back", { ...payload, reason: "drop-on-source", cursorX: 30, cursorY: BELOW_STRIP });
        await settle();
        cleanup();
        const bare = await mount("gone");
        bare("tearoff:cancel-back", { ...payload, reason: "drop-on-source", cursorX: 30, cursorY: ON_STRIP });
        await settle();
        expect(hub.restore).not.toHaveBeenCalled();
    });

    it("puts the tab back on Escape, which has no cursor to test", async () => {
        const fire = await mount();
        fire("tearoff:cancel-back", { ...payload, reason: "escape" });
        await vi.waitFor(() => expect(hub.restore).toHaveBeenCalledWith("t9", "ws-torn", "ws-origin", 2, false));
    });
});
