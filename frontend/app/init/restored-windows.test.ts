// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const openRestoredWindow = vi.fn<(w: unknown) => Promise<void>>();
const takeRestoredWindows = vi.fn<() => Promise<unknown[]>>();
vi.mock("@/app/store/services", () => ({ WindowService: { TakeRestoredWindows: () => takeRestoredWindows() } }));
vi.mock("@/store/global", () => ({ getApi: () => ({ openRestoredWindow }) }));

import { reopenRestoredWindows } from "./restored-windows";

describe("reopenRestoredWindows", () => {
    beforeEach(() => {
        openRestoredWindow.mockReset().mockResolvedValue(undefined);
        takeRestoredWindows.mockReset();
        vi.spyOn(console, "warn").mockImplementation(() => {});
    });

    it("opens the other windows when one of them fails to open", async () => {
        takeRestoredWindows.mockResolvedValue([{ n: 1 }, { n: 2 }, { n: 3 }]);
        openRestoredWindow.mockRejectedValueOnce(new Error("no window"));
        await reopenRestoredWindows();
        expect(openRestoredWindow.mock.calls.map(([w]) => w)).toEqual([{ n: 1 }, { n: 2 }, { n: 3 }]);
    });
});
