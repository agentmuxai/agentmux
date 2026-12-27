// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { remotePaneBlockDef } from "@/app/view/agent/open-remote-pane";
import type { RemoteComputerInfo } from "@/types/rpc/RemoteComputerInfo";
import { remoteSections, type RemoteRow, type SwarmOtherInstances } from "./swarm-remote";
import { isOpenable, openRemoteComputer, openRemoteRow, pairRemoteRow, type RemoteOpenDeps } from "./swarm-remote-open";

const ATRIUM: RemoteComputerInfo = { id: "c-atrium", hostname: "Atrium", address: "192.0.2.2:7000", paired_ms: 1 };

function row(over: { tier?: "host" | "lan" | "cloud"; stale?: boolean; paired?: string; provider?: string } = {}): RemoteRow {
    return {
        section: {
            key: "h/stable",
            host: "atrium",
            pairedComputer: over.paired,
            title: "atrium",
            badge: "LAN",
            tier: over.tier ?? "lan",
            platform: null,
            stale: over.stale ?? false,
            seenAtMs: 0,
            agents: [],
        },
        agent: { name: "Posa", block_id: "b1", provider: over.provider ?? "claude" },
    };
}

function deps() {
    const opened: Array<[string, string, { agentName: string; provider?: string }]> = [];
    const d: RemoteOpenDeps = {
        pair: vi.fn(async () => ATRIUM),
        open: async (computer, agent, opts) => {
            opened.push([computer, agent, opts]);
        },
    };
    return { d, opened };
}

describe("a remote row in the Swarm", () => {
    it("opens only for an agent of a LAN computer seen lately", () => {
        expect(isOpenable(row())).toBe(true);
        expect(isOpenable(row({ stale: true }))).toBe(false);
        expect(isOpenable(row({ tier: "host" }))).toBe(false);
        expect(isOpenable(row({ tier: "cloud" }))).toBe(false);
    });

    it("carries the paired computer srv says its instance is, and nothing else links a row to one", () => {
        const data: SwarmOtherInstances = {
            hostname: "niche",
            channel: "stable",
            hosts: [
                { host_id: "lan:ubuntu#1", display_name: "ubuntu (1)", tier: "lan", channels: [{ channel: "stable", seen_at_ms: 1, stale: false, agents: [{ name: "A", block_id: "" }] }] },
                { host_id: "lan:ubuntu#2", display_name: "ubuntu (2)", tier: "lan", channels: [{ channel: "dev", seen_at_ms: 1, stale: false, paired_computer: "c-41", agents: [{ name: "B", block_id: "" }] }, { channel: "stable", seen_at_ms: 1, stale: false, agents: [{ name: "B2", block_id: "" }] }] },
            ],
        };
        expect(remoteSections(data).map((s) => [s.host, s.pairedComputer])).toEqual([
            ["ubuntu (1)", undefined],
            ["ubuntu (2)", "c-41"],
            ["ubuntu (2)", undefined],
        ]);
    });

    it("opens a pane for the agent on the computer its host is paired as", async () => {
        const { d, opened } = deps();
        expect(await openRemoteRow(row({ paired: "c-atrium" }), d)).toEqual({ kind: "opened" });
        expect(opened).toEqual([["c-atrium", "Posa", { agentName: "Posa", provider: "claude" }]]);
    });

    it("asks for the pairing link when its host is not paired, and opens nothing", async () => {
        const { d, opened } = deps();
        expect(await openRemoteRow(row(), d)).toEqual({ kind: "unpaired" });
        expect(opened).toEqual([]);
    });

    it("says my own computer has not ticked Watch, and asks for no link", async () => {
        const mine = row();
        mine.section.myComputer = true;
        const { d } = deps();
        expect(await openRemoteRow(mine, d)).toEqual({ kind: "not_ticked" });
    });

    it("pairs with the link that was pasted, then opens the pane on the computer it paired with", async () => {
        const { d, opened } = deps();
        const computer = await pairRemoteRow("  agentmux://pair?x  ", d);
        expect(d.pair).toHaveBeenCalledWith("agentmux://pair?x");
        await openRemoteComputer(row(), computer.id, d);
        expect(opened.map((o) => o.slice(0, 2))).toEqual([["c-atrium", "Posa"]]);
    });
});

describe("the block a remote pane opens with", () => {
    it("names the computer and the agent, carries an agent id no local agent has, and says nothing of driving", () => {
        const meta = remotePaneBlockDef({ computer: "c-atrium", agent: "Posa" }, { agentName: "Posa", provider: "claude" }).meta as Record<string, unknown>;
        expect(meta).toMatchObject({ view: "agent", agentId: "remote:c-atrium:Posa", "remote:computer": "c-atrium", "remote:agent": "Posa", agentName: "Posa", agentProvider: "claude" });
        expect(typeof meta.agentOutputFormat).toBe("string");
        expect(Object.keys(meta).filter((k) => /driv|write|input/i.test(k))).toEqual([]);
    });

    it("leaves the output format to the pane's default when the provider is not known", () => {
        const meta = remotePaneBlockDef({ computer: "c", agent: "a" }).meta as Record<string, unknown>;
        expect(meta.agentOutputFormat).toBeUndefined();
        expect(meta.agentName).toBe("a");
    });
});
