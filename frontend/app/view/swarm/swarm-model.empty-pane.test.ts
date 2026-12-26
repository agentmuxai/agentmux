// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane taken back to My Agents keeps its stopped controller, so srv still tracks its block: with no agent in it, it
 * is no row, and so is neither counted nor a broadcast target.
 */

import * as mos from "@/store/mos";
import { describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    tracked: vi.fn(async () => ({ block_ids: ["left", "agent", "named", "terminal"] })),
}));

vi.mock("@/app/store/mps", () => ({ muxEventSubscribe: () => () => {}, onMuxEvent: () => () => {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: new Proxy(
        {},
        {
            get: (_t, name) =>
                name === "AgentTrackedBlocksCommand" ? rpc.tracked : async () => [],
        }
    ),
}));

const metas: Record<string, Record<string, unknown>> = {
    left: { view: "agent" },
    agent: { view: "agent", agentId: "a1", agentName: "Anna" },
    named: { view: "agent", agentName: "Bo" },
    // A terminal running an agent's CLI is an agent too, and has neither.
    terminal: { view: "term" },
};

vi.spyOn(mos, "callBackendService").mockImplementation(async () => []);
vi.spyOn(mos, "getMuxObjectAtom").mockImplementation(
    ((oref: string) => () => ({ oid: oref.slice(6), meta: metas[oref.slice(6)] })) as typeof mos.getMuxObjectAtom
);
vi.spyOn(mos, "getMuxObjectLoadingAtom").mockImplementation(
    (() => () => false) as typeof mos.getMuxObjectLoadingAtom
);

import { SwarmViewModel } from "./swarm-model";

describe("Fleet rows", () => {
    it("leaves out an agent pane that holds no agent", async () => {
        const model = new SwarmViewModel("swarm-1");
        await vi.waitFor(() => expect(model.trackedBlockIdsAtom()).toHaveLength(4));

        expect(model.buildTree().map((node) => node.blockId)).toEqual(["agent", "named", "terminal"]);

        model.dispose();
    });
});
