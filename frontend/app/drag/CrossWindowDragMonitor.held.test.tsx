// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A window tab released off its strip but not out of its window is held: nothing tears it off, and the drag monitor
// still looks at what is under the pointer, so a release over another window's strip still joins that window
// (docs/specs/SPEC_PANE_TEAROFF_ACROSS_MONITORS_2026_12_26.md §6).

import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { api, tearOffTabToWindow, endLiveFollow } = vi.hoisted(() => ({
    tearOffTabToWindow: vi.fn(() => Promise.resolve()),
    endLiveFollow: vi.fn(),
    api: {
        getWindowLabel: vi.fn(() => Promise.resolve("main")),
        listWindows: vi.fn(() => Promise.resolve(["main", "other"])),
        startCrossDrag: vi.fn(() => Promise.resolve("drag-1")),
        updateCrossDrag: vi.fn(),
        completeCrossDrag: vi.fn(() => Promise.resolve()),
        cancelCrossDrag: vi.fn(() => Promise.resolve()),
        releaseDragCapture: vi.fn(() => Promise.resolve()),
        liveFollowEnd: vi.fn(() => Promise.resolve()),
        getMouseButtonState: vi.fn(() => Promise.resolve(false)),
        windows: { getCursorScreenPoint: vi.fn(() => Promise.resolve({ x: 2000, y: 120 })) },
    },
}));

vi.mock("@/store/global", () => ({
    atoms: { workspace: () => ({ oid: "ws-src", tabids: ["t1", "t2"] }), activeTabId: () => "t2" },
    getApi: () => api,
}));
vi.mock("@/util/util", () => ({ sleep: () => Promise.resolve() }));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({ askBeforeMoving: () => Promise.resolve(true), blocksOfTab: () => [] }));
vi.mock("./tear-off-tab", () => ({ tearOffTabToWindow }));
vi.mock("./live-follow", () => ({ endLiveFollow }));
vi.mock("./tear-off-pane", () => ({ tearOffPane: vi.fn() }));
vi.mock("./pane-tearoff", () => ({ paneDragPayload: vi.fn(), paneTearOffOf: vi.fn() }));
vi.mock("./pane-tab-tearoff", () => ({ handlePaneTabDragEnd: vi.fn() }));
vi.mock("./tear-off-pool-helper", () => ({ openTearOffWindow: vi.fn() }));
vi.mock("./tearoff-snapshot", () => ({
    paneDragCandidate: () => null,
    pressIsOnTab: () => false,
    prewarmTearOffSnapshot: vi.fn(),
    takeTearOffSnapshot: vi.fn(),
    takeWindowTabSnapshot: vi.fn(),
}));
vi.mock("./native-picture-probe", () => ({ probeNativePicture: () => false }));
vi.mock("./native-cancel", () => ({ endedByEscape: () => Promise.resolve(false) }));
vi.mock("./host-escape", () => ({ hostEscapeSeen: () => false }));
vi.mock("./drag-stall", () => ({ dragWasStalled: () => false }));
vi.mock("./window-drag-events", () => ({ onWindowDrag: () => () => {} }));
vi.mock("@/app/tab/tab-grab-offset", () => ({ getTabGrabOffset: () => null }));

import { CrossWindowDragMonitor as CoreMonitor, type CrossWindowDragPlatform } from "./CrossWindowDragMonitor.core";
import { CrossWindowDragMonitor as Win32Monitor } from "./CrossWindowDragMonitor.win32";
import { getCurrentDragPayload, holdTabInWindow, setCurrentDragPayload, tearOffFromTabBar } from "./drag-payload";

/** Linux: the monitor itself joins a tab to the window under the pointer. */
const linux: CrossWindowDragPlatform = {
    label: "linux",
    maybeElsewhere: () => false,
    tabsClearHitWindow: false,
    retryWhenMaybeElsewhere: false,
    tearOffPaneOptions: () => ({}),
    openTabTearOffWindow: () => Promise.resolve(),
};

// The monitors add their listeners after an await, where no cleanup is owned, so the test takes them off itself:
// one left on would take the next test's payload.
let added: Parameters<typeof document.addEventListener>[] = [];
beforeEach(() => {
    const add = document.addEventListener.bind(document);
    vi.spyOn(document, "addEventListener").mockImplementation((...args: Parameters<typeof document.addEventListener>) => {
        added.push(args);
        add(...args);
    });
});
afterEach(() => {
    for (const [type, listener, options] of added) document.removeEventListener(type, listener, options);
    added = [];
    vi.mocked(document.addEventListener).mockRestore();
});

const settle = () => new Promise((r) => setTimeout(r, 0));

/** A window-tab drag ends with its payload still set, `held` or not. */
async function release(monitor: () => unknown, held: boolean) {
    const host = document.body.appendChild(document.createElement("div"));
    const dispose = render(monitor as never, host);
    await settle();
    setCurrentDragPayload({ kind: "tab", tabId: "t1", workspaceId: "ws-src" });
    if (held) holdTabInWindow();
    document.dispatchEvent(new MouseEvent("dragend", { screenX: 2000, screenY: 120 }));
    await settle();
    await settle();
    dispose();
    host.remove();
}

describe.each([
    ["Windows", () => <Win32Monitor />],
    ["Linux", () => <CoreMonitor platform={linux} />],
])("a window tab released, %s", (_name, monitor) => {
    beforeEach(() => {
        vi.clearAllMocks();
        setCurrentDragPayload(null);
        api.updateCrossDrag.mockResolvedValue(null);
    });

    it("with no window under the pointer tears off", async () => {
        await release(monitor, false);
        expect(tearOffTabToWindow).toHaveBeenCalledOnce();
    });

    it("held inside the margin tears nothing off, and the drag is ended", async () => {
        await release(monitor, true);
        expect(tearOffTabToWindow).not.toHaveBeenCalled();
        expect(api.cancelCrossDrag).toHaveBeenCalledWith("drag-1");
        expect(getCurrentDragPayload()).toBeNull();
    });
});

describe("a held window tab over another window", () => {
    beforeEach(() => vi.clearAllMocks());

    // Two windows side by side, or one lying over the other: the hit test answers the other window.
    it("still joins it where the monitor does the join", async () => {
        api.updateCrossDrag.mockResolvedValue("other");
        await release(() => <CoreMonitor platform={linux} />, true);
        expect(api.completeCrossDrag).toHaveBeenCalledWith("drag-1", "other", expect.any(Number), expect.any(Number));
        expect(tearOffTabToWindow).not.toHaveBeenCalled();
    });

    it("leaves the join to the host on Windows, and releases the mouse capture", async () => {
        api.updateCrossDrag.mockResolvedValue("other");
        await release(() => <Win32Monitor />, true);
        expect(api.releaseDragCapture).toHaveBeenCalled();
        expect(tearOffTabToWindow).not.toHaveBeenCalled();
    });
});

// The window opens where the picture that followed the cursor was, so the picture lasts until the window is asked for.
describe("a release the drag's own end reports late, Windows", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        vi.useFakeTimers();
    });
    afterEach(() => vi.useRealTimers());

    it("keeps the picture for the window the fallback is opening", async () => {
        let answer: (at: { x: number; y: number }) => void = () => {};
        api.windows.getCursorScreenPoint.mockImplementationOnce(() => new Promise((r) => { answer = r; }));
        const host = document.body.appendChild(document.createElement("div"));
        const dispose = render(() => <Win32Monitor />, host);
        await vi.advanceTimersByTimeAsync(0);
        setCurrentDragPayload({ kind: "tab", tabId: "t1", workspaceId: "ws-src" });
        // The pointer leaves the window, and the fallback finds the button up.
        document.dispatchEvent(new MouseEvent("dragleave"));
        await vi.advanceTimersByTimeAsync(800);
        document.dispatchEvent(new MouseEvent("dragend", { screenX: 2000, screenY: 120 }));
        await vi.advanceTimersByTimeAsync(0);
        expect(endLiveFollow).not.toHaveBeenCalled();
        answer({ x: 2000, y: 120 });
        await vi.advanceTimersByTimeAsync(0);
        expect(tearOffTabToWindow).toHaveBeenCalledOnce();
        dispose();
        host.remove();
    });
});

describe("a release the window's tab bar took, Windows", () => {
    beforeEach(() => vi.clearAllMocks());

    it("keeps the picture for the window the tab bar is opening, and ends a later drag's", async () => {
        const host = document.body.appendChild(document.createElement("div"));
        const dispose = render(() => <Win32Monitor />, host);
        await settle();
        setCurrentDragPayload({ kind: "tab", tabId: "t1", workspaceId: "ws-src" });
        tearOffFromTabBar();
        setCurrentDragPayload(null);
        document.dispatchEvent(new MouseEvent("dragend"));
        await settle();
        expect(endLiveFollow).not.toHaveBeenCalled();
        document.dispatchEvent(new MouseEvent("dragend"));
        await settle();
        expect(endLiveFollow).toHaveBeenCalledOnce();
        dispose();
        host.remove();
    });
});
