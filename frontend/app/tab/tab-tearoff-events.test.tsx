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
    move: vi.fn<(...args: unknown[]) => Promise<void>>(async () => {}),
    /** The host: whether this window's answer still counts. */
    answer: vi.fn<(...args: unknown[]) => Promise<boolean>>(async () => true),
    /** The person's answer for a tab with unsaved text: true lets it go. */
    ask: vi.fn<(blocks: string[]) => Promise<boolean>>(async () => true),
    /** Blocks with unsaved text. */
    unsaved: [] as string[],
    focus: vi.fn<(label: string) => Promise<{ foreground: boolean }>>(async () => ({ foreground: true })),
    platform: "macos" as "macos" | "windows" | "linux",
    /** Linux: what this window does with a tab from another window, dropped on it (foreign-drop.ts). */
    dropped: undefined as undefined | ((data: unknown, e: { clientX: number; clientY: number }) => void),
    tabs: ["tab-a", "tab-b"],
}));

vi.mock("@/store/global", () => ({
    getApi: () => ({
        listen: async (event: string, cb: (payload: unknown) => void) => {
            hub.handlers.set(event, cb);
            return () => hub.handlers.delete(event);
        },
        closeWindowByLabel: hub.closeWindow,
        getWindowLabel: async () => "main",
        answerTabDrop: hub.answer,
        focusWindow: hub.focus,
    }),
}));
vi.mock("../store/services", () => ({ WorkspaceService: { RestoreTornOffTab: hub.restore, MoveTabToWorkspace: hub.move } }));
vi.mock("@/util/platformutil", async (importOriginal) => ({
    ...(await importOriginal<Record<string, unknown>>()),
    isWindows: () => hub.platform === "windows",
    isMacOS: () => hub.platform === "macos",
    isLinux: () => hub.platform === "linux",
}));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({ askBeforeMoving: hub.ask, blocksOfTab: (tab: string) => [`block-of-${tab}`] }));
vi.mock("@/app/view/editor/editor-unsaved", () => ({ unsavedBlocks: (blocks: string[]) => blocks.filter((b) => hub.unsaved.includes(b)) }));
vi.mock("@/app/drag/foreign-drop", () => ({
    acceptWindowTabsFromOtherWindows: (_label: string, target: { merge: typeof hub.dropped }) => {
        hub.dropped = target.merge;
        return () => {};
    },
}));

import { insertionPoint, setInsertionPoint, tabWrapperRefs } from "./tabbar-dnd";
import { useTabTearOffEvents } from "./tab-tearoff-events";
import { askForTab, letTabsLeave } from "@/app/drag/tab-leaving";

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
            () => hub.tabs
        );
        return <div />;
    });
    await vi.waitFor(() => expect(hub.handlers.has("tearoff:cancel-back")).toBe(true));
    return (event: string, payload: unknown) => hub.handlers.get(event)!(payload);
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 20));
const ON_STRIP = 15;
const BELOW_STRIP = 200;

beforeEach(() => {
    hub.handlers.clear();
    hub.restore.mockClear();
    hub.closeWindow.mockClear();
    hub.move.mockClear();
    hub.answer.mockReset().mockResolvedValue(true);
    hub.ask.mockReset().mockResolvedValue(true);
    hub.focus.mockClear();
    hub.unsaved = [];
    hub.platform = "macos";
    hub.dropped = undefined;
    hub.tabs = ["tab-a", "tab-b"];
    tabWrapperRefs.clear();
    setInsertionPoint(null);
});
afterEach(() => {
    cleanup();
    stopSource();
});

/** The page of `window-2`, which the dropped tab is in: `isLastTab` as it is when the tab goes. */
let stopSource = () => {};
const source = (isLastTab = false) => (stopSource = letTabsLeave("window-2", () => ({ isLastTab })));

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

describe("tabdrag:merge-direct", () => {
    const payload = { tabId: "t9", fromWsId: "ws-from", sourceWindowLabel: "window-2", isLastTab: false, drag: 7, cursorX: 120, cursorY: ON_STRIP };

    it("on the strip: says that it takes the tab before it moves it, and puts it where it was dropped", async () => {
        source();
        const fire = await mount();
        fire("tabdrag:merge-direct", payload);
        await vi.waitFor(() => expect(hub.move).toHaveBeenCalledWith("t9", "ws-from", "ws-1", 1));
        expect(hub.answer.mock.calls).toEqual([[7, true]]);
        expect(hub.answer.mock.invocationCallOrder[0]).toBeLessThan(hub.move.mock.invocationCallOrder[0]);
    });

    it("takes a torn-off window's only tab and closes that window", async () => {
        source(true);
        const fire = await mount();
        fire("tabdrag:merge-direct", { ...payload, isLastTab: true });
        await vi.waitFor(() => expect(hub.closeWindow).toHaveBeenCalledWith("window-2"));
        expect(hub.restore).toHaveBeenCalledWith("t9", "ws-from", "ws-1", 1);
        expect(hub.answer.mock.calls).toEqual([[7, true]]);
    });

    it("moves nothing when its answer comes too late: the source has torn the tab off", async () => {
        hub.answer.mockResolvedValue(false);
        source(true);
        const fire = await mount();
        fire("tabdrag:merge-direct", payload);
        fire("tabdrag:merge-direct", { ...payload, isLastTab: true });
        await settle();
        expect(hub.answer).toHaveBeenCalledWith(7, true);
        expect(hub.ask).not.toHaveBeenCalled();
        expect(hub.move).not.toHaveBeenCalled();
        expect(hub.restore).not.toHaveBeenCalled();
        expect(hub.closeWindow).not.toHaveBeenCalled();
    });

    it("moves nothing when the host can't be asked", async () => {
        hub.answer.mockRejectedValue(new Error("no such command"));
        source();
        const fire = await mount();
        fire("tabdrag:merge-direct", payload);
        await settle();
        expect(hub.move).not.toHaveBeenCalled();
    });

    it("moves nothing while the person is asked about unsaved text, however long, and then the tab", async () => {
        let answer = (_go: boolean) => {};
        hub.ask.mockReturnValue(new Promise((resolve) => (answer = resolve)));
        source();
        const fire = await mount();
        fire("tabdrag:merge-direct", payload);
        await vi.waitFor(() => expect(hub.ask).toHaveBeenCalledWith(["block-of-t9"]));
        await settle();
        expect(hub.move).not.toHaveBeenCalled();
        // A tab opened here meanwhile does not shift the place it was dropped at.
        hub.tabs = ["tab-new", "tab-a", "tab-b"];
        answer(true);
        await vi.waitFor(() => expect(hub.move).toHaveBeenCalledWith("t9", "ws-from", "ws-1", 2));
    });

    it.each([false, true])("leaves the tab where it is when the person keeps the text (its window's only tab: %s)", async (isLastTab) => {
        hub.ask.mockResolvedValue(false);
        source(isLastTab);
        const fire = await mount();
        fire("tabdrag:merge-direct", { ...payload, isLastTab });
        await vi.waitFor(() => expect(hub.ask).toHaveBeenCalled());
        await settle();
        expect(hub.move).not.toHaveBeenCalled();
        expect(hub.restore).not.toHaveBeenCalled();
        expect(hub.closeWindow).not.toHaveBeenCalled();
    });

    it("stays behind the window with the question, and comes forward once the tab has arrived", async () => {
        let answer = (_go: boolean) => {};
        hub.ask.mockReturnValue(new Promise((resolve) => (answer = resolve)));
        hub.unsaved = ["block-of-t9"];
        source(true);
        const fire = await mount();
        fire("tabdrag:merge-direct", { ...payload, isLastTab: true });
        await vi.waitFor(() => expect(hub.focus).toHaveBeenCalledWith("window-2"));
        await settle();
        expect(hub.focus).not.toHaveBeenCalledWith("main");
        answer(true);
        await vi.waitFor(() => expect(hub.focus).toHaveBeenLastCalledWith("main"));
        expect(hub.focus.mock.invocationCallOrder.at(-1)).toBeGreaterThan(hub.closeWindow.mock.invocationCallOrder[0]);
    });

    it("raises no window when there was nothing to ask, or the person keeps the tab", async () => {
        source();
        const fire = await mount();
        fire("tabdrag:merge-direct", payload);
        await vi.waitFor(() => expect(hub.move).toHaveBeenCalled());
        await settle();
        expect(hub.focus).not.toHaveBeenCalled();
        hub.unsaved = ["block-of-t9"];
        hub.ask.mockResolvedValue(false);
        fire("tabdrag:merge-direct", payload);
        await vi.waitFor(() => expect(hub.focus).toHaveBeenCalled());
        await settle();
        expect(hub.focus).not.toHaveBeenCalledWith("main");
    });

    it("does not close a window that got another tab while the person was asked", async () => {
        source(false);
        const fire = await mount();
        fire("tabdrag:merge-direct", { ...payload, isLastTab: true });
        await vi.waitFor(() => expect(hub.move).toHaveBeenCalled());
        expect(hub.restore).not.toHaveBeenCalled();
        expect(hub.closeWindow).not.toHaveBeenCalled();
    });

    it.each([
        ["over the window's body", { cursorY: BELOW_STRIP }],
        ["from a window on the same workspace", { fromWsId: "ws-1" }],
        ["the main window's last tab", { sourceWindowLabel: "main", isLastTab: true }],
    ])("%s: says that it leaves the tab, and moves nothing", async (_what, release) => {
        source();
        const fire = await mount();
        fire("tabdrag:merge-direct", { ...payload, ...release });
        await settle();
        expect(hub.answer.mock.calls).toEqual([[7, false]]);
        expect(hub.ask).not.toHaveBeenCalled();
        expect(hub.move).not.toHaveBeenCalled();
        expect(hub.restore).not.toHaveBeenCalled();
    });

    describe.each(["windows", "linux"] as const)("on %s", (platform) => {
        const HOOK = platform === "windows";
        /** The tab is let go on this window's strip: Windows' hook says so, on Linux it is a drop on this page. */
        async function drop(data: Record<string, unknown> = {}) {
            hub.platform = platform;
            const fire = await mount();
            const dropped = { ...payload, ...data };
            if (HOOK) return fire("tabdrag:merge-direct", dropped);
            await vi.waitFor(() => expect(hub.dropped).toBeDefined());
            const { drag: _drag, cursorX, cursorY, ...tab } = dropped;
            hub.dropped!(tab, { clientX: cursorX, clientY: cursorY });
        }

        it("asks the window the tab is in, and moves nothing until the person has answered", async () => {
            let answer = (_go: boolean) => {};
            hub.ask.mockReturnValue(new Promise((resolve) => (answer = resolve)));
            hub.unsaved = ["block-of-t9"];
            source();
            await drop();
            await vi.waitFor(() => expect(hub.ask).toHaveBeenCalledWith(["block-of-t9"]));
            await settle();
            expect(hub.move).not.toHaveBeenCalled();
            answer(true);
            await vi.waitFor(() => expect(hub.move).toHaveBeenCalledWith("t9", "ws-from", "ws-1", 1));
        });

        it.each([false, true])("leaves the tab where it is when the person keeps the text (its window's only tab: %s)", async (isLastTab) => {
            hub.ask.mockResolvedValue(false);
            source(isLastTab);
            await drop({ isLastTab });
            await vi.waitFor(() => expect(hub.ask).toHaveBeenCalled());
            await settle();
            expect(hub.move).not.toHaveBeenCalled();
            expect(hub.restore).not.toHaveBeenCalled();
            expect(hub.closeWindow).not.toHaveBeenCalled();
        });

        it("takes a window's only tab and closes that window", async () => {
            source(true);
            await drop({ isLastTab: true });
            await vi.waitFor(() => expect(hub.closeWindow).toHaveBeenCalledWith("window-2"));
            expect(hub.restore).toHaveBeenCalledWith("t9", "ws-from", "ws-1", 1);
        });

        it(HOOK ? "tells the host, and moves nothing when that comes too late" : "asks the host nothing", async () => {
            hub.answer.mockResolvedValue(false);
            source();
            await drop();
            await settle();
            expect(hub.answer.mock.calls).toEqual(HOOK ? [[7, true]] : []);
            expect(hub.move).toHaveBeenCalledTimes(HOOK ? 0 : 1);
        });
    });
});

describe("a tab of this window dropped on another one", () => {
    // This window is `main`, with the tabs `tab-a` and `tab-b`.
    it("goes, once the person agrees", async () => {
        await mount();
        await expect(askForTab("tab-a", "main")).resolves.toEqual({ isLastTab: false });
        expect(hub.ask).toHaveBeenCalledWith(["block-of-tab-a"]);
    });

    it("stays when it is gone meanwhile, or is now the main window's only tab", async () => {
        await mount();
        hub.ask.mockImplementation(async () => {
            hub.tabs = ["tab-a"];
            return true;
        });
        await expect(askForTab("tab-b", "main")).resolves.toBeNull();
        await expect(askForTab("tab-a", "main")).resolves.toBeNull();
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
