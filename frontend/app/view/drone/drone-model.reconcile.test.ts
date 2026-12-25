// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * When a streamed run terminates, the persisted row is reconciled onto the canvas — but only while
 * that run is still the active one. Starting another run or opening another drone while the
 * terminal refresh is in flight drops the stale backfill.
 */

import { describe, expect, it, vi } from "vitest";

type Handler = (data: unknown) => void;
const handlers = new Map<string, Handler>();
let runsImpl: () => Promise<unknown> = () => Promise.resolve([]);
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: () => runsImpl(),
        GetDroneCommand: (_c: unknown, { id }: { id: string }) => Promise.resolve({ id, name: id, graph: { nodes: [], edges: [] } }),
        GetDroneStateCommand: () => Promise.resolve({ revision: 1 }),
        GetDronePayloadSchemaCommand: () => Promise.resolve({ by_hand: [], jobs: [] }),
        UpsertDroneCommand: (_c: unknown, wf: unknown) => Promise.resolve(wf),
        RunDroneCommand: () => Promise.resolve({ run_id: "run-old" }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (topic: string, cb: Handler) => {
        handlers.set(topic, cb);
        return () => undefined;
    },
}));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { DroneViewModel } from "./drone-model";

const flush = async () => {
    for (let i = 0; i < 12; i++) await Promise.resolve();
};

const terminalRow = {
    id: "run-old",
    drone_id: "d1",
    status: "done",
    output: "ok",
    error: null,
    block_states: { block1: { status: "skipped", output: null, error: null } },
};

let blockSeq = 0;
/** A model that opened d1 and started run-old, with the terminal runs refresh held pending. */
async function startedModel() {
    const model = new DroneViewModel({ blockId: `reconcile-block-${++blockSeq}`, meta: () => ({}) } as unknown as PaneTabHostContext);
    await model.openDrone("d1");
    await flush();
    await model.run();
    await flush();
    let answer: (rows: unknown) => void = () => undefined;
    const pending = new Promise<unknown>((resolve) => (answer = resolve));
    runsImpl = () => pending;
    handlers.get("dronerun:run-old")!({ kind: "run_done", output: "ok" });
    return { model, answerRuns: (rows: unknown) => answer(rows) };
}

describe("DroneViewModel terminal reconcile", () => {
    it("backfills the persisted statuses when the terminated run is still active", async () => {
        const { model, answerRuns } = await startedModel();
        answerRuns([terminalRow]);
        await flush();
        expect(model.blockStatusAtom()).toEqual({ block1: "skipped" });
        model.dispose();
    });

    it("drops the backfill when another drone opened while the refresh was pending", async () => {
        const { model, answerRuns } = await startedModel();
        const opening = model.openDrone("d2");
        await flush();
        answerRuns([terminalRow]);
        await opening;
        await flush();
        expect(model.blockStatusAtom()).toEqual({});
        model.dispose();
    });
});

describe("DroneViewModel steps that started before the subscription", () => {
    const going = (status: string) => ({
        id: "run-old",
        drone_id: "d1",
        status,
        block_states: { a: { status: "running" }, b: { status: "pending" }, c: { status: "done" } },
    });
    const run = async (row: unknown) => {
        runsImpl = () => Promise.resolve([row]);
        const model = new DroneViewModel({ blockId: `reconcile-block-${++blockSeq}`, meta: () => ({}) } as unknown as PaneTabHostContext);
        await model.openDrone("d1");
        await flush();
        await model.run();
        await flush();
        return model;
    };

    it("shows the running and the waiting ones from the run's row, and lets a live event change them", async () => {
        const model = await run(going("running"));
        expect(model.blockStatusAtom()).toEqual({ a: "running", b: "waiting-for-slot" });
        handlers.get("dronerun:run-old")!({ kind: "agent_slot", block_id: "b", waiting: false });
        expect(model.blockStatusAtom()).toEqual({ a: "running", b: "running" });
        model.dispose();
    });

    it("does not call a step running when the run as a whole is waiting", async () => {
        const model = await run(going("waiting"));
        expect(model.blockStatusAtom()).toEqual({ b: "waiting-for-slot" });
        model.dispose();
    });
});
