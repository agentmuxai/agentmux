// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Fleet's and Atlas's models together (swarm-reload.ts): the events both hear make one request for each list, after
 * the window, and after a pause while the person types.
 */

import { WpsEvent } from "@/app/store/mps-events";
import * as mos from "@/store/mos";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ handlers: new Map<string, Set<(data: unknown) => void>>() }));
const rpc = vi.hoisted(() => ({ tracked: vi.fn(), background: vi.fn(), other: vi.fn() }));

vi.mock("@/app/store/mps", () => ({
    muxEventSubscribe: vi.fn(() => () => {}),
    onMuxEvent: (eventType: string, handler: (data: unknown) => void) => {
        const set = hub.handlers.get(eventType) ?? new Set();
        hub.handlers.set(eventType, set.add(handler));
        return () => void set.delete(handler);
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: new Proxy(
        {},
        {
            get: (_t, name) => {
                if (name === "AgentTrackedBlocksCommand") return rpc.tracked;
                if (name === "ListBackgroundTasksCommand") return rpc.background;
                if (name === "SwarmOtherInstancesCommand") return rpc.other;
                return async () => ({});
            },
        }
    ),
}));
const backend = vi.spyOn(mos, "callBackendService").mockImplementation(async () => []);

import { __markInputForTests, __resetStreamSchedulerForTests } from "../agent/stream-scheduler";
import { TYPING_PAUSE_MS } from "../agent/typing-pace";
import { SwarmViewModel } from "./swarm-model";
import { RELOAD_WINDOW_MS } from "./swarm-reload";

const run = (ms: number) => vi.advanceTimersByTimeAsync(ms);
const fire = (event: string) => hub.handlers.get(event)?.forEach((handler) => handler({}));
const listReads = (method: string) => backend.mock.calls.filter((c) => c[1] === method).length;

let models: SwarmViewModel[] = [];

beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(performance, "now").mockImplementation(() => Date.now());
    __resetStreamSchedulerForTests();
    hub.handlers.clear();
    backend.mockClear();
    rpc.tracked.mockReset().mockResolvedValue({ block_ids: [] });
    rpc.background.mockReset().mockResolvedValue([]);
    rpc.other.mockReset().mockResolvedValue(null);
});
afterEach(() => {
    models.forEach((m) => m.dispose());
    models = [];
    __resetStreamSchedulerForTests();
    vi.useRealTimers();
});

/** A Fleet pane's model and an Atlas pane's, opened together, their first load done. */
async function fleetAndAtlas(): Promise<void> {
    models = [new SwarmViewModel("fleet"), new SwarmViewModel("atlas")];
    await run(0);
}

describe("Fleet and Atlas open together", () => {
    it("load each list once", async () => {
        await fleetAndAtlas();

        expect(rpc.tracked).toHaveBeenCalledTimes(1);
        expect(rpc.background).toHaveBeenCalledTimes(1);
        expect(listReads("ListDispatches")).toBe(1);
    });

    it("read the tracked blocks once for a burst of processes starting and ending", async () => {
        await fleetAndAtlas();
        rpc.tracked.mockClear();

        for (let i = 0; i < 20; i++) {
            fire(WpsEvent.AgentProcessAdded);
            fire(WpsEvent.AgentProcessExited);
        }
        await run(RELOAD_WINDOW_MS);

        expect(rpc.tracked).toHaveBeenCalledTimes(1);
    });

    it("read nothing while the person types, then once after the pause", async () => {
        await fleetAndAtlas();
        rpc.tracked.mockClear();

        fire(WpsEvent.AgentProcessAdded);
        await run(RELOAD_WINDOW_MS - 100);
        __markInputForTests();
        await run(TYPING_PAUSE_MS - 1);
        expect(rpc.tracked).not.toHaveBeenCalled();

        await run(1);
        expect(rpc.tracked).toHaveBeenCalledTimes(1);
    });

    it("keep what one of them asked for when the other closes", async () => {
        await fleetAndAtlas();
        rpc.tracked.mockClear();

        fire(WpsEvent.AgentProcessAdded);
        models[1].dispose();
        await run(RELOAD_WINDOW_MS);

        expect(rpc.tracked).toHaveBeenCalledTimes(1);
    });
});
