// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A tab dragged out of its window whose new window fails to open goes back where it was.

import { beforeEach, describe, expect, it, vi } from "vitest";
import { tearOffTabToWindow } from "./tear-off-tab";

const tearOffTab = vi.fn();
const restoreTornOffTab = vi.fn();
vi.mock("@/app/store/services", () => ({
    WorkspaceService: {
        TearOffTab: (...a: unknown[]) => tearOffTab(...a),
        RestoreTornOffTab: (...a: unknown[]) => restoreTornOffTab(...a),
    },
}));
vi.mock("@/util/logger", () => ({ Logger: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() } }));

const source = { oid: "ws-src", tabids: ["t0", "tab-1", "t2"], pinnedtabids: ["p0", "pin-1"] };

describe("tearOffTabToWindow", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        tearOffTab.mockResolvedValue("ws-new");
        restoreTornOffTab.mockResolvedValue(undefined);
    });

    it("opens a window on the tab's new workspace and leaves it there", async () => {
        const open = vi.fn().mockResolvedValue(undefined);
        await tearOffTabToWindow("tab-1", source, open);
        expect(tearOffTab).toHaveBeenCalledWith("tab-1", "ws-src");
        expect(open).toHaveBeenCalledWith("ws-new");
        expect(restoreTornOffTab).not.toHaveBeenCalled();
    });

    it("puts the tab back where it was when the window fails to open", async () => {
        const open = vi.fn().mockRejectedValue(new Error("no window"));
        await expect(tearOffTabToWindow("tab-1", source, open)).rejects.toThrow("no window");
        expect(restoreTornOffTab).toHaveBeenCalledWith("tab-1", "ws-new", "ws-src", 1, false);
    });

    it("puts a pinned tab back among the pinned ones", async () => {
        const open = vi.fn().mockRejectedValue(new Error("no window"));
        await expect(tearOffTabToWindow("pin-1", source, open)).rejects.toThrow();
        expect(restoreTornOffTab).toHaveBeenCalledWith("pin-1", "ws-new", "ws-src", 1, true);
    });

    it("reads the tab's place before the move changes the source", async () => {
        const live = { oid: "ws-src", tabids: ["t0", "tab-1"], pinnedtabids: [] as string[] };
        tearOffTab.mockImplementation(async () => {
            live.tabids = ["t0"];
            return "ws-new";
        });
        await expect(tearOffTabToWindow("tab-1", live, () => Promise.reject(new Error("no window")))).rejects.toThrow();
        expect(restoreTornOffTab).toHaveBeenCalledWith("tab-1", "ws-new", "ws-src", 1, false);
    });

    it("opens nothing when the tab was not moved", async () => {
        tearOffTab.mockResolvedValue("");
        const open = vi.fn();
        await tearOffTabToWindow("tab-1", source, open);
        expect(open).not.toHaveBeenCalled();
    });
});
