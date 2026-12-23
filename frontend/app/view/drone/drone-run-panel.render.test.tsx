// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The open drone's runs, at the foot of the canvas. Real DroneViewModel and DroneView; only RPC is mocked.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

let runs: unknown[] = [];
const listRuns = vi.fn((_req: unknown) => Promise.resolve(runs));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: (_client: unknown, req: unknown) => listRuns(req),
        ListBundlesCommand: () => Promise.resolve([]),
        GetDroneStateCommand: () => Promise.resolve({ revision: 1 }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";

let model: DroneViewModel | null = null;

vi.stubGlobal(
    "ResizeObserver",
    class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
);

afterEach(() => {
    cleanup();
    model?.dispose();
    model = null;
    runs = [];
    listRuns.mockClear();
    vi.useRealTimers();
});

const run = (status: string) => ({ id: "0123456789abcdef", drone_id: "drone-1", status, started_at: 1, ended_at: null, block_states: {}, output: "", error: "" });

/** The canvas of an open drone whose last read of its runs found `status`. */
async function openWith(status: string) {
    vi.useFakeTimers();
    model = new DroneViewModel({ blockId: "drone-test-block", meta: () => ({ "drone:section": "drones" }) } as any);
    model.showCanvas();
    model.setPayloadSchema({ by_hand: [], triggers: [], jobs: [] });
    (model as any).setDraftStore("id", "drone-1");
    runs = [run(status)];
    await model.refreshRuns("drone-1");
    const view = render(() => <DroneView model={model!} />);
    return () => view.container.querySelector(".drone-runpanel-status")!.textContent;
}

describe("the open drone's runs", () => {
    it.each(["waiting", "running", "needs_attention"])("are read again while one is %s, so it is seen to end", async (status) => {
        const shown = await openWith(status);
        expect(shown()).toBe(status);
        runs = [run("done")];
        await vi.advanceTimersByTimeAsync(6_000);
        expect(shown()).toBe("done");
    });

    it("are left alone once every one has ended", async () => {
        await openWith("done");
        listRuns.mockClear();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(listRuns).not.toHaveBeenCalled();
    });
});
