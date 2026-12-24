// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// "Pause all agent browsing" is read from srv when the app starts, with or
// without the status bar, and follows srv's event after that.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    list: vi.fn(),
    onEvent: null as null | ((d: { paused: boolean; since_ms: number | null; by: string | null }) => void),
    pause: vi.fn(),
    reconnect: null as null | (() => void),
}));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: (_name: string, fn: typeof h.onEvent) => (h.onEvent = fn) }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { BrowserGrantsListCommand: h.list, BrowserGrantsPauseAllCommand: h.pause } }));
vi.mock("@/app/store/domain-store", () => ({ onReconnectRefresh: (fn: () => void) => ((h.reconnect = fn), () => {}) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { browserPauseAll, browserPauseAllFailure, setAgentBrowsingPaused, startBrowserPauseAll } from "./browser-pause-all";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("browser-pause-all store", () => {
    it("reads a switch a restart left on, tries again when srv isn't answering yet, and follows the event", async () => {
        h.list.mockRejectedValueOnce(new Error("not ready")).mockResolvedValue({ pause_all: { paused: true, since_ms: 5, by: null } });
        vi.spyOn(console, "warn").mockImplementation(() => {});
        startBrowserPauseAll();
        await vi.advanceTimersByTimeAsync(0);
        expect(browserPauseAll().paused).toBe(false);
        await vi.advanceTimersByTimeAsync(3000);
        expect(browserPauseAll()).toEqual({ paused: true, since_ms: 5, by: null });
        h.onEvent!({ paused: false, since_ms: null, by: null });
        expect(browserPauseAll().paused).toBe(false);
        // Started again from a status item or Settings, it doesn't read twice.
        startBrowserPauseAll();
        expect(h.list).toHaveBeenCalledTimes(2);
    });

    it("reads the switch again after a reconnect, so a change made while the window was cut off shows", async () => {
        h.list.mockReset().mockResolvedValue({ pause_all: { paused: false, since_ms: null, by: null } });
        h.onEvent!({ paused: true, since_ms: 1, by: null });
        expect(browserPauseAll().paused).toBe(true);
        expect(h.reconnect).not.toBeNull();
        h.reconnect!();
        await vi.advanceTimersByTimeAsync(0);
        expect(h.list).toHaveBeenCalledTimes(1);
        expect(browserPauseAll().paused).toBe(false);
    });

    it("keeps the reason a change was refused, for the places that show the switch, until a change goes through", async () => {
        h.pause.mockRejectedValueOnce(new Error("srv is restarting"));
        await expect(setAgentBrowsingPaused(true)).rejects.toThrow("srv is restarting");
        expect(browserPauseAllFailure()).toBe("srv is restarting");
        h.pause.mockResolvedValueOnce({ paused: true, since_ms: 2, by: null });
        await setAgentBrowsingPaused(true);
        expect(browserPauseAllFailure()).toBeNull();
        expect(browserPauseAll().paused).toBe(true);
    });
});
