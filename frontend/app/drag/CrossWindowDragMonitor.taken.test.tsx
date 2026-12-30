// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// macOS and Windows: a window tab let go over another window's strip joins that window, so the drag monitor of the window it came
// from must not tear it off as well.

import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { api, tearOffTabToWindow, endLiveFollow, hub } = vi.hoisted(() => ({
    hub: { windows: false },
    endLiveFollow: vi.fn(),
    tearOffTabToWindow: vi.fn(() => Promise.resolve()),
    api: {
        getWindowLabel: vi.fn(() => Promise.resolve("main")),
        listWindows: vi.fn(() => Promise.resolve(["main", "window-2"])),
        startCrossDrag: vi.fn(() => Promise.resolve("drag-1")),
        updateCrossDrag: vi.fn(() => Promise.resolve(null)),
        completeCrossDrag: vi.fn(() => Promise.resolve()),
        cancelCrossDrag: vi.fn(() => Promise.resolve()),
        tabDropTaken: vi.fn(),
        releaseDragCapture: vi.fn(() => Promise.resolve()),
        windows: { getCursorScreenPoint: vi.fn(() => Promise.resolve({ x: 2000, y: 120 })) },
    },
}));

vi.mock("@/store/global", () => ({
    atoms: { workspace: () => ({ oid: "ws-src", tabids: ["t1", "t2"] }), activeTabId: () => "t2" },
    getApi: () => api,
}));
vi.mock("@/util/util", () => ({ sleep: () => Promise.resolve() }));
vi.mock("@/util/platformutil", async (importOriginal) => ({
    ...(await importOriginal<Record<string, unknown>>()),
    isMacOS: () => !hub.windows,
    isWindows: () => hub.windows,
    isLinux: () => false,
}));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({ askBeforeMoving: () => Promise.resolve(true), blocksOfTab: () => [] }));
vi.mock("./tear-off-tab", () => ({ tearOffTabToWindow }));
vi.mock("./live-follow", () => ({ endLiveFollow }));
vi.mock("./tearoff-snapshot", () => ({
    paneDragCandidate: () => null,
    pressIsOnTab: () => false,
    prewarmTearOffSnapshot: vi.fn(),
    takeTearOffSnapshot: vi.fn(),
    takeWindowTabSnapshot: vi.fn(),
}));
vi.mock("./native-picture-probe", () => ({ probeNativePicture: () => false }));
vi.mock("./host-escape", () => ({ hostEscapeSeen: () => false }));
vi.mock("@/app/tab/tab-grab-offset", () => ({ getTabGrabOffset: () => null }));
vi.mock("./tear-off-pane", () => ({ tearOffPane: vi.fn() }));
vi.mock("./pane-tearoff", () => ({ paneDragPayload: vi.fn(), paneTearOffOf: vi.fn() }));
vi.mock("./pane-tab-tearoff", () => ({ handlePaneTabDragEnd: vi.fn() }));
vi.mock("./tear-off-pool-helper", () => ({ openTearOffWindow: vi.fn() }));
vi.mock("./native-cancel", () => ({ endedByEscape: () => Promise.resolve(false) }));
vi.mock("./drag-stall", () => ({ dragWasStalled: () => false }));
vi.mock("./window-drag-events", () => ({ onWindowDrag: () => () => {} }));

import { CrossWindowDragMonitor as DarwinMonitor } from "./CrossWindowDragMonitor.darwin";
import { CrossWindowDragMonitor as Win32Monitor } from "./CrossWindowDragMonitor.win32";
import { setCurrentDragPayload } from "./drag-payload";

// The monitor adds its listener after an await, where no cleanup is owned, so the test takes it off itself.
let added: Parameters<typeof document.addEventListener>[] = [];
beforeEach(() => {
    vi.clearAllMocks();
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

async function release() {
    const host = document.body.appendChild(document.createElement("div"));
    const dispose = render(() => (hub.windows ? <Win32Monitor /> : <DarwinMonitor />), host);
    await settle();
    setCurrentDragPayload({ kind: "tab", tabId: "t1", workspaceId: "ws-src" });
    document.dispatchEvent(new MouseEvent("dragend", { screenX: 2000, screenY: 120 }));
    await settle();
    await settle();
    dispose();
    host.remove();
}

describe.each([
    ["macOS", false],
    ["Windows", true],
])("a window tab let go outside its window, %s", (_name, windows) => {
    beforeEach(() => {
        hub.windows = windows;
    });

    it("is not torn off when another window takes it", async () => {
        api.tabDropTaken.mockResolvedValue(true);
        await release();
        expect(api.tabDropTaken).toHaveBeenCalledWith("t1");
        expect(tearOffTabToWindow).not.toHaveBeenCalled();
        expect(api.startCrossDrag).not.toHaveBeenCalled();
        // The picture of the window that would have opened goes; off Windows there is none.
        if (windows) expect(endLiveFollow).toHaveBeenCalled();
    });

    it("is torn off when none does", async () => {
        api.tabDropTaken.mockResolvedValue(false);
        await release();
        expect(tearOffTabToWindow).toHaveBeenCalledOnce();
        expect(api.completeCrossDrag).toHaveBeenCalledOnce();
    });
});
