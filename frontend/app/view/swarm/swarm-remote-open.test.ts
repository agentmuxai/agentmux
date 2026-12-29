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
        ask: vi.fn(async () => ({ outcome: "not_ticked", computer: "", port: 0 })),
        kept: vi.fn(async () => true),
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
        // The row's name for the computer goes with the pane: its heading has it even if the pairing is gone by the time it opens.
        expect(opened).toEqual([["c-atrium", "Posa", { agentName: "Posa", provider: "claude", computerName: "atrium" }]]);
    });

    it("asks again, and opens with the new pairing, when the one the row carries is no longer kept", async () => {
        const stale = row({ paired: "c-old" });
        stale.section.myComputer = "i-atrium";
        const { d, opened } = deps();
        d.kept = vi.fn(async () => false);
        d.ask = vi.fn(async () => ({ outcome: "connected", computer: "c-new", port: 0 }));
        expect(await openRemoteRow(stale, d)).toEqual({ kind: "opened" });
        expect(d.kept).toHaveBeenCalledWith("c-old");
        expect(d.ask).toHaveBeenCalledWith("i-atrium");
        expect(opened.map((o) => o.slice(0, 2))).toEqual([["c-new", "Posa"]]);
    });

    it("opens nothing on a pairing that is no longer kept when the ask brings none", async () => {
        const stale = row({ paired: "c-old" });
        stale.section.myComputer = "i-atrium";
        const { d, opened } = deps();
        d.kept = vi.fn(async () => false);
        expect(await openRemoteRow(stale, d)).toEqual({ kind: "not_ticked" });
        expect(opened).toEqual([]);
    });

    it("asks for the pairing link when a pairing by link is no longer kept", async () => {
        const { d, opened } = deps();
        d.kept = vi.fn(async () => false);
        expect(await openRemoteRow(row({ paired: "c-old" }), d)).toEqual({ kind: "unpaired" });
        expect(opened).toEqual([]);
    });

    it("asks for the pairing link when its host is not paired, and opens nothing", async () => {
        const { d, opened } = deps();
        expect(await openRemoteRow(row(), d)).toEqual({ kind: "unpaired" });
        expect(opened).toEqual([]);
    });

    it("asks my own computer it holds no pairing for, and opens the pane when that brings one", async () => {
        const mine = row();
        mine.section.myComputer = "i-atrium";
        const { d, opened } = deps();
        d.ask = vi.fn(async () => ({ outcome: "connected", computer: "c-new", port: 0 }));
        expect(await openRemoteRow(mine, d)).toEqual({ kind: "opened" });
        expect(d.ask).toHaveBeenCalledWith("i-atrium");
        expect(opened.map((o) => o.slice(0, 2))).toEqual([["c-new", "Posa"]]);
    });

    it("says what stands in the way of my own computer, and asks for no link", async () => {
        const mine = row();
        mine.section.myComputer = "i-atrium";
        const { d, opened } = deps();
        const answers = (outcome: string, port = 0) => {
            d.ask = vi.fn(async () => ({ outcome, computer: "", port }));
            return openRemoteRow(mine, d);
        };
        expect(await answers("not_ticked")).toEqual({ kind: "not_ticked" });
        expect(await answers("blocked")).toEqual({ kind: "blocked" });
        expect(await answers("unreached", 29706)).toEqual({ kind: "unreached", port: 29706 });
        expect(opened).toEqual([]);
    });

    it("asks for the pairing link for my own computer whose AgentMux is too old to be asked", async () => {
        const mine = row();
        mine.section.myComputer = "i-atrium";
        const { d } = deps();
        d.ask = vi.fn(async () => ({ outcome: "too_old", computer: "", port: 0 }));
        expect(await openRemoteRow(mine, d)).toEqual({ kind: "unpaired" });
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

    it("keeps the computer's name when it is given one, for its heading", () => {
        const meta = remotePaneBlockDef({ computer: "c", agent: "a" }, { computerName: "atrium" }).meta as Record<string, unknown>;
        expect(meta["remote:computer_name"]).toBe("atrium");
        expect(Object.keys(remotePaneBlockDef({ computer: "c", agent: "a" }).meta as object)).not.toContain("remote:computer_name");
    });

    it("leaves the output format to the pane's default when the provider is not known", () => {
        const meta = remotePaneBlockDef({ computer: "c", agent: "a" }).meta as Record<string, unknown>;
        expect(meta.agentOutputFormat).toBeUndefined();
        expect(meta.agentName).toBe("a");
    });
});
