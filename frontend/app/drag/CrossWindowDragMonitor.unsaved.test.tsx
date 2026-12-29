// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Windows: a pane let go over another window is built again there from what is saved, so this window asks about what is not,
// as it does before a tear-off.

import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { api, hub, askBeforeMoving } = vi.hoisted(() => ({
    hub: { over: "window-2" as string | null },
    askBeforeMoving: vi.fn(() => Promise.resolve(true)),
    api: {
        getWindowLabel: vi.fn(() => Promise.resolve("main")),
        startCrossDrag: vi.fn(() => Promise.resolve("drag-1")),
        updateCrossDrag: vi.fn(),
        completeCrossDrag: vi.fn(() => Promise.resolve()),
        cancelCrossDrag: vi.fn(() => Promise.resolve()),
        releaseDragCapture: vi.fn(() => Promise.resolve()),
        windows: { getCursorScreenPoint: vi.fn(() => Promise.resolve({ x: 2000, y: 120 })) },
    },
}));

vi.mock("@/store/global", () => ({
    atoms: { workspace: () => ({ oid: "ws-src", tabids: ["t1"] }), activeTabId: () => "t1" },
    getApi: () => api,
}));
vi.mock("@/util/util", () => ({ sleep: () => Promise.resolve() }));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({ askBeforeMoving, blocksOfTab: () => [] }));
vi.mock("./tear-off-tab", () => ({ tearOffTabToWindow: vi.fn() }));
vi.mock("./live-follow", () => ({ endLiveFollow: vi.fn() }));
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
vi.mock("./pane-tearoff", () => ({
    paneDragPayload: () => ({ blockId: "b1" }),
    paneTearOffOf: () => ({ blockId: "b1", members: ["b1", "b2"] }),
}));
vi.mock("./pane-tab-tearoff", () => ({ handlePaneTabDragEnd: vi.fn() }));
vi.mock("./tear-off-pool-helper", () => ({ openTearOffWindow: vi.fn() }));
vi.mock("./native-cancel", () => ({ endedByEscape: () => Promise.resolve(false) }));
vi.mock("./drag-stall", () => ({ dragWasStalled: () => false }));
vi.mock("./window-drag-events", () => ({ onWindowDrag: () => () => {} }));

import { CrossWindowDragMonitor } from "./CrossWindowDragMonitor.win32";
import { setCurrentDragPayload } from "./drag-payload";

let added: Parameters<typeof document.addEventListener>[] = [];
beforeEach(() => {
    vi.clearAllMocks();
    api.updateCrossDrag.mockImplementation(() => Promise.resolve(hub.over));
    askBeforeMoving.mockResolvedValue(true);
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

async function releasePane() {
    const host = document.body.appendChild(document.createElement("div"));
    const dispose = render(() => <CrossWindowDragMonitor />, host);
    await settle();
    setCurrentDragPayload({ kind: "tile", node: {} } as never);
    document.dispatchEvent(new MouseEvent("dragend", { screenX: 2000, screenY: 120 }));
    await settle();
    await settle();
    dispose();
    host.remove();
}

describe("a pane let go over another window", () => {
    it("stays where it was when the person keeps their unsaved text", async () => {
        askBeforeMoving.mockResolvedValue(false);
        await releasePane();
        expect(askBeforeMoving).toHaveBeenCalledWith(["b1", "b2"]);
        expect(api.completeCrossDrag).not.toHaveBeenCalled();
        expect(api.cancelCrossDrag).toHaveBeenCalledWith("drag-1");
    });

    it("moves once nothing unsaved is left or they discard it", async () => {
        await releasePane();
        expect(askBeforeMoving).toHaveBeenCalledWith(["b1", "b2"]);
        expect(api.completeCrossDrag).toHaveBeenCalledWith("drag-1", "window-2", 2000, 120);
    });
});
