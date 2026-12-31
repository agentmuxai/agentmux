// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Agents of the person's other computers in the palette: which get a row, and how two of a name are told apart.

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";

import type { RemoteHost, SwarmOtherInstances } from "@/app/view/swarm/swarm-remote";

const h = vi.hoisted(() => ({ read: vi.fn(async () => ({ hostname: "here", channel: "stable", hosts: [] })) }));

vi.mock("@/app/store/global", () => ({ pushNotification: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { SwarmOtherInstancesCommand: h.read } }));
vi.mock("@/perf/instant-path", () => ({ afterPaint: (run: () => void) => run() }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { remoteAgentEntries } from "./palette-agent-entries";
import { sortCommands } from "./palette-groups";
import { offeredRows, useRemoteAgentRows } from "./palette-remote-agents";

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
        const rows = offeredRows(data([host("macOS", { paired: "c1" }), host("Linux", { mine: "i2" })]));
        const made = remoteAgentEntries(rows, vi.fn());
        expect(made.map((e) => [e.label, e.detail])).toEqual([
            ["Korp", "Linux · waiting on you"],
            ["Korp", "macOS · waiting on you"],
        ]);
        expect(new Set(made.map((e) => e.id)).size).toBe(2);
        const here = { id: "agent:z", label: "Zed", category: "Agent", execute: () => {} };
        expect(sortCommands([...made, here])[0]).toBe(here);
    });

    it("leaves out what choosing could do nothing with: a computer that is off, unpaired, or not on the LAN", () => {
        const offered = offeredRows(
            data([host("off", { paired: "c1", stale: true }), host("stranger"), host("far", { tier: "cloud", mine: "i3" })])
        );
        expect(offered).toEqual([]);
    });

    it("reads again when a kept palette is shown again", () => {
        const [live, setLive] = createSignal(false);
        const dispose = createRoot((done) => {
            useRemoteAgentRows(live);
            return done;
        });
        const before = h.read.mock.calls.length;
        setLive(true);
        expect(h.read.mock.calls.length).toBe(before + 1);
        dispose();
    });
});
