// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The open drone's runs, at the foot of the canvas. Real DroneViewModel and DroneView; only RPC is mocked.

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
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

const run = (status: string) => ({
    id: "0123456789abcdef",
    drone_id: "drone-1",
    status,
    started_at: 1,
    ended_at: null,
    block_states: {},
    output: "",
    error: status === "needs_attention" ? "block send was running when the run stopped and it has effects" : "",
});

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

    it.each(["done", "failed", "cancelled", "interrupted"])("are left alone once every one has ended, %s included", async (status) => {
        await openWith(status);
        listRuns.mockClear();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(listRuns).not.toHaveBeenCalled();
    });
});

describe("a run that stopped mid-step, in the open drone", () => {
    const answers = () => document.querySelector(".drone-runpanel .drone-run-answer");

    it("is answered in its own row", async () => {
        await openWith("needs_attention");
        expect(answers()?.textContent).toContain("Run the step again");
    });

    it("keeps what is being typed while the runs are read again", async () => {
        await openWith("needs_attention");
        fireEvent.click([...answers()!.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Skip the step")!);
        fireEvent.input(answers()!.querySelector("textarea")!, { target: { value: "already sent" } });
        runs = [run("needs_attention")];
        await vi.advanceTimersByTimeAsync(11_000);
        expect(answers()!.querySelector("textarea")!.value).toBe("already sent");
    });

    it.each(["waiting", "running", "done"])("is the only kind with answers, not one that is %s", async (status) => {
        await openWith(status);
        expect(answers()).toBeNull();
    });
});

describe("a run whose step waits for a free agent slot", () => {
    it("says so instead of saying it is running", async () => {
        const shown = await openWith("running");
        runs = [{ ...run("running"), block_states: { ask: { status: "pending" } } }];
        await vi.advanceTimersByTimeAsync(6_000);
        expect(shown()).toBe("waiting for an agent");
    });
});
