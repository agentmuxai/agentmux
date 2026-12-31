// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Agents of the person's other computers in the palette: which get a row, and how two of a name are told apart.

import { describe, expect, it, vi } from "vitest";

import type { RemoteHost, SwarmOtherInstances } from "@/app/view/swarm/swarm-remote";

vi.mock("@/app/store/global", () => ({ pushNotification: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { remoteAgentEntries } from "./palette-agent-entries";
import { offeredRows } from "./palette-remote-agents";

const host = (name: string, over: { tier?: RemoteHost["tier"]; stale?: boolean; paired?: string; mine?: string } = {}): RemoteHost => ({
    host_id: name,
    display_name: name,
    tier: over.tier ?? "lan",
    channels: [
        {
            channel: "stable",
            seen_at_ms: 1,
            stale: over.stale ?? false,
            paired_computer: over.paired,
            my_computer: over.mine,
            agents: [{ name: "Korp", block_id: "b1", status: "waiting" }],
        },
    ],
});

const data = (hosts: RemoteHost[]): SwarmOtherInstances => ({ hostname: "here", channel: "stable", hosts });

describe("the palette's agents on other computers", () => {
    it("lists a paired computer's and my own computer's agent, each with its computer's name", () => {
        const rows = offeredRows(data([host("area54", { paired: "c1" }), host("charlie", { mine: "i2" })]));
        const made = remoteAgentEntries(rows, vi.fn());
        expect(made.map((e) => [e.label, e.detail])).toEqual([
            ["Korp", "area54 · waiting on you"],
            ["Korp", "charlie · waiting on you"],
        ]);
        expect(new Set(made.map((e) => e.id)).size).toBe(2);
    });

    it("leaves out what choosing could do nothing with: a computer that is off, unpaired, or not on the LAN", () => {
        const offered = offeredRows(
            data([host("off", { paired: "c1", stale: true }), host("stranger"), host("far", { tier: "cloud", mine: "i3" })])
        );
        expect(offered).toEqual([]);
    });
});
