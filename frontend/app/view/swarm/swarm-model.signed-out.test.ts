// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * #53117: in Fleet, after an app restart, an agent whose launch stopped at sign-in has no controller,
 * so AgentTrackedBlocksCommand does not return its block. Because its pane is open beside Fleet,
 * it must be listed as a normal row in Fleet with its signed-out state, once, and never under
 * "Running with no pane". An agent that really runs with no pane is still listed there.
 */

import * as mos from "@/store/mos";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import { describe, expect, it, vi } from "vitest";
import { agentsWithoutRow } from "./swarm-runtime";

const rpc = vi.hoisted(() => ({
    tracked: vi.fn(async () => ({ block_ids: ["live-agent"] })),
}));

const runtimeRows = vi.hoisted(() => ({
    rows: [] as AgentRuntime[],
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
vi.mock("@/app/store/agent-runtime-live", () => ({
    sharedAgentRuntime: () => ({
        rows: () => runtimeRows.rows,
        rowOf: (id: string) => runtimeRows.rows.find((r) => r.agent_id === id),
        rowOfBlock: (blockId: string) => runtimeRows.rows.find((r) => r.block_id === blockId),
    }),
}));

const metas: Record<string, Record<string, unknown>> = {
    "live-agent": { view: "agent", agentId: "live", agentName: "LiveAgent" },
    "open-signed-out": {
        view: "agent",
        agentId: "signed-out-1",
        agentName: "SignedOutAgent",
        "agent:launch_blocked": "sign_in",
    },
    "parked-signed-out": {
        view: "agent",
        agentId: "parked-1",
        agentName: "ParkedSignedOutAgent",
        "agent:parked": true,
    },
};

vi.spyOn(mos, "callBackendService").mockImplementation(async () => []);
vi.spyOn(mos, "getMuxObjectAtom").mockImplementation(
    ((oref: string) => () => ({ oid: oref.slice(6), meta: metas[oref.slice(6)] })) as typeof mos.getMuxObjectAtom
);
vi.spyOn(mos, "getMuxObjectLoadingAtom").mockImplementation(
    (() => () => false) as typeof mos.getMuxObjectLoadingAtom
);

import { SwarmViewModel } from "./swarm-model";
import { unavailableOfMeta } from "@/app/store/agent-unavailable";

const makeRuntimeRow = (agent_id: string, state: AgentRuntime["state"], extra: Partial<AgentRuntime> = {}): AgentRuntime => ({
    agent_id,
    state,
    desired: state === "stopped" || state === "error" ? "stopped" : "running",
    name: agent_id,
    provider: "claude",
    icon: "",
    runtime: "host",
    ...extra,
});

describe("Fleet rows after restart for signed-out agent (#53117)", () => {
    it("lists an agent whose launch stopped at sign-in as a normal row once, and never under 'Running with no pane'", async () => {
        runtimeRows.rows = [
            makeRuntimeRow("live", "idle", { name: "LiveAgent", block_id: "live-agent" }),
            makeRuntimeRow("signed-out-1", "signed_out", {
                name: "SignedOutAgent",
                block_id: "open-signed-out",
            }),
        ];

        const model = new SwarmViewModel("swarm-1");
        await vi.waitFor(() => expect(model.trackedBlockIdsAtom()).toHaveLength(1));

        const tree = model.buildTree();
        const treeBlockIds = tree.map((n) => n.blockId);

        // It must appear as a normal row in the tree
        expect(treeBlockIds).toContain("open-signed-out");
        // Exactly once
        expect(treeBlockIds.filter((id) => id === "open-signed-out")).toHaveLength(1);

        // Its state is signed out
        const meta = metas["open-signed-out"];
        expect(unavailableOfMeta(meta, false, Date.now())).toEqual(
            expect.objectContaining({ reason: "signed_out" })
        );

        // It must NOT be in stopped (so it never appears under "Running with no pane")
        const unlisted = agentsWithoutRow(runtimeRows.rows, new Set(treeBlockIds));
        expect(unlisted.map((r) => r.agent_id)).not.toContain("signed-out-1");

        model.dispose();
    });

    it("still lists an agent that really runs with no pane under 'Running with no pane'", async () => {
        runtimeRows.rows = [
            makeRuntimeRow("live", "idle", { name: "LiveAgent", block_id: "live-agent" }),
            makeRuntimeRow("parked-1", "signed_out", {
                name: "ParkedSignedOutAgent",
                block_id: "parked-signed-out",
            }),
            makeRuntimeRow("headless-1", "signed_out", {
                name: "HeadlessSignedOutAgent",
            }),
        ];

        const model = new SwarmViewModel("swarm-1");
        await vi.waitFor(() => expect(model.trackedBlockIdsAtom()).toHaveLength(1));

        const tree = model.buildTree();
        const treeBlockIds = tree.map((n) => n.blockId);

        // A parked block or headless agent must NOT be included as an open pane row
        expect(treeBlockIds).not.toContain("parked-signed-out");

        // agentsWithoutRow MUST include both agents that really run with no pane
        const unlisted = agentsWithoutRow(runtimeRows.rows, new Set(treeBlockIds));
        expect(unlisted.map((r) => r.agent_id)).toEqual(["headless-1", "parked-1"]);

        model.dispose();
    });
});
