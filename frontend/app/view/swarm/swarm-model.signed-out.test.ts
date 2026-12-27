// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * #53117: in Fleet, after an app restart, an agent whose launch stopped at sign-in has no controller,
 * so AgentTrackedBlocksCommand does not return its block. Because its pane is open beside Fleet,
 * it must be listed as a normal row in Fleet once, and never under "Running with no pane".
 * An agent that really runs with no pane (parked or headless) is still listed under "Running with no pane".
 * An agent that is stopped whose pane is open stays in "Stopped" (agentsWithoutRow) with its Start button.
 */

import * as mos from "@/store/mos";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { agentsWithoutRow } from "./swarm-runtime";
import { hasProcess } from "@/app/store/agent-runtime";
import { _resetOpenAgentBlockIdsMemoForTest } from "./swarm-open-panes";
import { signedOutBySrv } from "./swarm-model-facts";
import { projectUnavailable } from "@/app/view/agent/unavailable/unavailable-projection";

const runsWithoutPane = (agent: Pick<AgentRuntime, "state">): boolean => hasProcess(agent.state);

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
    "open-stopped": {
        view: "agent",
        agentId: "stopped-1",
        agentName: "StoppedAgent",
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
    beforeEach(() => {
        _resetOpenAgentBlockIdsMemoForTest();
    });

    it("verifies row placement: signed-out with open pane is a normal row; parked/headless run with no pane; stopped with open pane stays under Stopped", async () => {
        runtimeRows.rows = [
            makeRuntimeRow("live", "idle", { name: "LiveAgent", block_id: "live-agent" }),
            makeRuntimeRow("signed-out-1", "signed_out", {
                name: "SignedOutAgent",
                block_id: "open-signed-out",
            }),
            makeRuntimeRow("stopped-1", "stopped", {
                name: "StoppedAgent",
                block_id: "open-stopped",
            }),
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

        // 1. Signed out + open pane: appears as a normal row in the tree exactly once
        expect(treeBlockIds).toContain("open-signed-out");
        expect(treeBlockIds.filter((id) => id === "open-signed-out")).toHaveLength(1);

        // Stopped agent whose pane is open has no controller after restart: must NOT be moved into tree
        expect(treeBlockIds).not.toContain("open-stopped");

        // Parked or headless must NOT be in the tree
        expect(treeBlockIds).not.toContain("parked-signed-out");

        // 2. agentsWithoutRow separation into "Running with no pane" and "Stopped"
        const unlisted = agentsWithoutRow(runtimeRows.rows, new Set(treeBlockIds));
        const runningWithoutPane = unlisted.filter(runsWithoutPane);
        const stoppedAgents = unlisted.filter((a) => !runsWithoutPane(a));

        // Signed out with open pane is NOT under "Running with no pane"
        expect(runningWithoutPane.map((r) => r.agent_id)).not.toContain("signed-out-1");

        // Parked or no pane: still under "Running with no pane"
        expect(runningWithoutPane.map((r) => r.agent_id)).toEqual(["headless-1", "parked-1"]);

        // Stopped + open pane: still under "Stopped"
        expect(stoppedAgents.map((r) => r.agent_id)).toEqual(["stopped-1"]);

        model.dispose();
    });

    it("a launch-blocked agent's normal row says Signed out with 11663's words", () => {
        runtimeRows.rows = [
            makeRuntimeRow("signed-out-1", "signed_out", {
                name: "SignedOutAgent",
                block_id: "open-signed-out",
            }),
        ];
        const unavail = signedOutBySrv("open-signed-out");
        expect(unavail).toEqual({ reason: "signed_out", notSignedIn: true });
        const p = projectUnavailable(unavail!, Date.now());
        expect(p.chip).toBe("Signed out");
        expect(p.line).toBe("Needs sign-in");
        expect(p.tooltip).toBe("This agent isn't signed in, so it can't take a turn until you sign in.");
    });
});
