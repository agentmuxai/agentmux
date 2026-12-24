// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The drone list follows srv's `drones:changed`, and stops when the pane is disposed. */

import { afterEach, describe, expect, it, vi } from "vitest";

const listDrones = vi.fn();
const listRuns = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: (...args: unknown[]) => listDrones(...args),
        ListDroneRunsCommand: (...args: unknown[]) => listRuns(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const handlers = new Map<string, () => void>();
const unsubscribed: string[] = [];
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, handler: () => void) => {
        handlers.set(event, handler);
        return () => {
            unsubscribed.push(event);
            handlers.delete(event);
        };
    },
}));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { DroneViewModel } from "./drone-model";

const flush = async () => {
    for (let i = 0; i < 5; i++) await Promise.resolve();
};

describe("DroneViewModel and drones:changed", () => {
    afterEach(() => {
        listDrones.mockReset();
        listRuns.mockReset();
        handlers.clear();
        unsubscribed.length = 0;
    });

    it("reads the list again when srv says a drone changed, and stops after dispose", async () => {
        listDrones.mockResolvedValue([{ id: "d1", name: "Nightly" }]);
        const model = new DroneViewModel({ blockId: "drone-changed-block", meta: () => ({}) } as unknown as PaneTabHostContext);
        await flush();
        expect(listDrones).toHaveBeenCalledTimes(1);
        expect(model.listAtom()).toEqual([{ id: "d1", name: "Nightly" }]);

        // An agent defines a drone: the open pane lists it without a reopen.
        listDrones.mockResolvedValue([{ id: "d1", name: "Nightly" }, { id: "d2", name: "From an agent" }]);
        handlers.get("drones:changed")!();
        await flush();
        expect(listDrones).toHaveBeenCalledTimes(2);
        expect(model.listAtom().map((d: { id: string }) => d.id)).toEqual(["d1", "d2"]);

        model.dispose();
        expect(unsubscribed).toContain("drones:changed");
        expect(handlers.has("drones:changed")).toBe(false);
    });

    // A run a trigger or an agent started has no subscription in this pane: `jobs:changed` is how it hears it ended.
    it("reads the open drone's runs again when a run changes, and stops after dispose", async () => {
        vi.useFakeTimers();
        try {
            listDrones.mockResolvedValue([]);
            listRuns.mockResolvedValue([{ id: "r1", status: "waiting" }]);
            const model = new DroneViewModel({ blockId: "drone-runs-block", meta: () => ({}) } as unknown as PaneTabHostContext);
            (model as any).setDraftStore("id", "d1");
            await model.refreshRuns("d1");
            expect(model.runsAtom().map((r) => r.status)).toEqual(["waiting"]);

            listRuns.mockResolvedValue([{ id: "r1", status: "done" }]);
            handlers.get("jobs:changed")!();
            handlers.get("jobs:changed")!();
            await vi.advanceTimersByTimeAsync(300);
            expect(model.runsAtom().map((r) => r.status)).toEqual(["done"]);
            expect(listRuns).toHaveBeenCalledTimes(2);

            model.dispose();
            expect(handlers.has("jobs:changed")).toBe(false);
        } finally {
            vi.useRealTimers();
        }
    });

    it("drops a runs answer for a drone that is no longer open", async () => {
        listDrones.mockResolvedValue([]);
        const model = new DroneViewModel({ blockId: "drone-stale-block", meta: () => ({}) } as unknown as PaneTabHostContext);
        (model as any).setDraftStore("id", "d2");
        listRuns.mockResolvedValue([{ id: "r1", status: "done" }]);
        await model.refreshRuns("d1");
        expect(model.runsAtom()).toEqual([]);
        model.dispose();
    });
});
