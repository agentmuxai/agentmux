// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import type { AgentDefinition } from "@/app/store/rpc-api";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { HistoryAgent } from "@/types/rpc/HistoryAgent";

import { pickUp } from "./pick-up";

const agent = (id: string, seat?: { qualifier: string }) => ({ id, name: id, seat }) as AgentDefinition;
const run = (id: string, over: Partial<AgentRuntime> = {}) => ({ agent_id: id, name: id, state: "idle", ...over }) as AgentRuntime;
const past = (id: string, at: number, deleted = false) => ({ definition_id: id, last_active_ms: at, deleted }) as HistoryAgent;
const wait = (agentId: string | undefined, since: number, blockId = `b-${agentId}`) => ({ agentId, blockId, since, what: "needs you" });

describe("pickUp", () => {
    it("never lets a recent agent push out one that waits, and counts the waiting ones that don't fit", () => {
        const runtime = [run("a"), run("b"), run("c", { state: "waiting_on_user", waiting_in: "browser" }), run("d"), run("e")];
        const list = pickUp(
            [wait("a", 1), wait("b", 2), wait(undefined, 3, "browser"), wait("d", 4), wait(undefined, 5, "a-vault-pane")],
            runtime,
            ["a", "b", "c", "d", "e"].map((id) => agent(id)),
            [past("e", 900)]
        );
        expect(list.rows.map((r) => [r.agent_id, r.state])).toEqual([["a", "waiting"], ["b", "waiting"], ["c", "waiting"]]);
        expect(list.moreWaiting).toBe(1);
    });

    it("offers no row that leads nowhere or is not the person's: deleted, moved away or a spawned worker", () => {
        const list = pickUp(
            [],
            [run("moved", { handover: {} as AgentRuntime["handover"] }), run("busy", { state: "working" })],
            [agent("gone"), agent("moved"), agent("worker", { qualifier: "spawned" }), agent("old"), agent("new"), agent("busy"), agent("never")],
            [past("gone", 9, true), past("moved", 8), past("worker", 7), past("old", 1), past("new", 2)]
        );
        expect(list.rows.map((r) => r.agent_id)).toEqual(["busy", "new", "old"]);
    });

    it("keeps a wait's own words, and drops ones that say nothing, so the row can say what the agent is on", () => {
        const waits = [{ ...wait("a", 1), what: "asks you a question" }, { ...wait("b", 2), what: "which date format?" }];
        const list = pickUp(waits, [run("a"), run("b")], [], []);
        expect(list.rows.map((r) => r.what)).toEqual([undefined, "which date format?"]);
    });
});
