// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The tab bar's commit-on-release tear-off: which destination window it opens,
// and when it may restore the tab after a failure (only when no window create
// was ever posted).

import { beforeEach, describe, expect, it, vi } from "vitest";
import { createTearOffTabAtRelease } from "./tab-tearoff-rpc";

const api = {
    getWindowLabel: vi.fn(),
    tearOffPoolPromote: vi.fn(),
    openWindowAtPosition: vi.fn(),
    tearOffSCMoveHandshake: vi.fn(),
    tabDropTaken: vi.fn(),
    liveFollowEnd: vi.fn(),
};
vi.mock("@/store/global", () => ({ getApi: () => api }));

let pending: Promise<unknown> | undefined;
vi.mock("@/util/util", () => ({
    fireAndForget: (f: () => Promise<unknown>) => {
        pending = f();
    },
}));

const tearOffTab = vi.fn();
const restoreTornOffTab = vi.fn();
vi.mock("../store/services", () => ({
    WorkspaceService: {
        TearOffTab: (...a: unknown[]) => tearOffTab(...a),
        RestoreTornOffTab: (...a: unknown[]) => restoreTornOffTab(...a),
    },
}));

const setCurrentDragPayload = vi.fn();
vi.mock("@/app/drag/CrossWindowDragMonitor", () => ({
    setCurrentDragPayload: (...a: unknown[]) => setCurrentDragPayload(...a),
}));
vi.mock("./tab-grab-offset", () => ({ tabAnchorOffset: () => null }));
const platform = vi.hoisted(() => ({ windows: false }));
vi.mock("@/util/platformutil", () => ({ isWindows: () => platform.windows, isMacOS: () => !platform.windows, isLinux: () => false }));
vi.mock("@/app/drag/tearoff-snapshot", () => ({ takeWindowTabSnapshot: vi.fn() }));
vi.mock("@/util/logger", () => ({ Logger: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() } }));

const workspace = { oid: "ws-src", tabids: ["t0", "tab-1"], pinnedtabids: [] } as unknown as Workspace;

async function tearOff(tabId = "tab-1"): Promise<void> {
    const release = createTearOffTabAtRelease(
        () => workspace,
        () => null as unknown as HTMLDivElement
    );
    release(tabId, { clientX: 5, clientY: 6 });
    await pending;
}

describe("tab tear-off on release", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        pending = undefined;
        api.getWindowLabel.mockResolvedValue("src-win");
        tearOffTab.mockResolvedValue("ws-new");
        restoreTornOffTab.mockResolvedValue(undefined);
        api.tabDropTaken.mockResolvedValue(false);
        api.liveFollowEnd.mockResolvedValue(undefined);
        platform.windows = false;
    });

    it.each([false, true])("leaves the tab alone when another window takes it (Windows: %s)", async (windows) => {
        platform.windows = windows;
        api.tabDropTaken.mockResolvedValue(true);
        await tearOff();
        // Windows: the picture of the window that would have opened goes too.
        expect(api.liveFollowEnd).toHaveBeenCalledTimes(windows ? 1 : 0);
        expect(api.tabDropTaken).toHaveBeenCalledWith("tab-1");
        expect(tearOffTab).not.toHaveBeenCalled();
    });

    it("leaves a tab alone that is not in this window any more, and asks the host nothing about it", async () => {
        await tearOff("tab-gone");
        expect(api.tabDropTaken).not.toHaveBeenCalled();
        expect(tearOffTab).not.toHaveBeenCalled();
    });

    it("tears it off when the host can't say", async () => {
        api.tabDropTaken.mockRejectedValue(new Error("no such command"));
        api.tearOffPoolPromote.mockResolvedValue("pool-win");
        await tearOff();
        expect(tearOffTab).toHaveBeenCalledWith("tab-1", "ws-src");
    });

    it("opens the destination from the warm pool and keeps the tab in the new workspace", async () => {
        api.tearOffPoolPromote.mockResolvedValue("pool-win");
        await tearOff();
        expect(api.tearOffPoolPromote).toHaveBeenCalledWith(
            "ws-new",
            expect.any(Number),
            expect.any(Number),
            expect.any(Number),
            expect.any(Number),
            undefined,
            undefined,
            undefined
        );
        expect(api.openWindowAtPosition).not.toHaveBeenCalled();
        expect(setCurrentDragPayload).toHaveBeenCalledWith(null);
        expect(restoreTornOffTab).not.toHaveBeenCalled();
    });

    it("falls back to the cold path when the pool rejects", async () => {
        api.tearOffPoolPromote.mockRejectedValue(new Error("pool exhausted"));
        api.openWindowAtPosition.mockResolvedValue("cold-win");
        await tearOff();
        expect(api.openWindowAtPosition).toHaveBeenCalledTimes(1);
        expect(setCurrentDragPayload).toHaveBeenCalledWith(null);
        expect(restoreTornOffTab).not.toHaveBeenCalled();
    });

    it("restores the tab to its source workspace when the cold path also fails", async () => {
        api.tearOffPoolPromote.mockRejectedValue(new Error("pool exhausted"));
        api.openWindowAtPosition.mockRejectedValue(new Error("create failed"));
        await tearOff();
        expect(restoreTornOffTab).toHaveBeenCalledWith("tab-1", "ws-new", "ws-src", 1, false);
        expect(setCurrentDragPayload).not.toHaveBeenCalled();
    });
});
