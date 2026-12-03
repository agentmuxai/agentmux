// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { remotePaneBlockDef } from "@/app/view/agent/open-remote-pane";
import type { RemoteComputerInfo } from "@/types/rpc/RemoteComputerInfo";
import type { RemoteRow } from "./swarm-remote";
import { isOpenable, openRemoteRow, pairAndOpenRemoteRow, pairedComputersNamed, type RemoteOpenDeps } from "./swarm-remote-open";

const AREA54: RemoteComputerInfo = { id: "c-area54", hostname: "Area54", address: "10.0.0.2:7000", paired_ms: 1 };

function row(over: { tier?: "host" | "lan" | "cloud"; stale?: boolean; host?: string; provider?: string } = {}): RemoteRow {
    return {
        section: { key: "h/stable", host: over.host ?? "area54", title: "area54", badge: "LAN", tier: over.tier ?? "lan", platform: null, stale: over.stale ?? false, seenAtMs: 0, agents: [] },
        agent: { name: "Posa", block_id: "b1", provider: over.provider ?? "claude" },
    };
}

function deps(computers: RemoteComputerInfo[] = [AREA54]) {
    const opened: Array<[string, string, { agentName: string; provider?: string }]> = [];
    const d: RemoteOpenDeps = {
        computers: async () => computers,
        pair: vi.fn(async () => AREA54),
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

    it("finds the paired computer by its name, whatever the case", () => {
        expect(pairedComputersNamed("AREA54 ", [AREA54]).map((c) => c.id)).toEqual(["c-area54"]);
        expect(pairedComputersNamed("charlie", [AREA54])).toEqual([]);
    });

    it("opens a pane for the agent when this computer is paired with its host", async () => {
        const { d, opened } = deps();
        expect(await openRemoteRow(row(), d)).toEqual({ kind: "opened" });
        expect(opened).toEqual([["c-area54", "Posa", { agentName: "Posa", provider: "claude" }]]);
    });

    it("does not guess between two paired computers of one name", async () => {
        const { d, opened } = deps([AREA54, { ...AREA54, id: "c-other" }]);
        await expect(openRemoteRow(row(), d)).rejects.toThrow(/More than one paired computer/);
        expect(opened).toEqual([]);
    });

    it("asks for the pairing link when it is not paired, and opens nothing", async () => {
        const { d, opened } = deps([]);
        expect(await openRemoteRow(row(), d)).toEqual({ kind: "unpaired" });
        expect(opened).toEqual([]);
    });

    it("pairs with the link that was pasted, then opens the pane on the computer it paired with", async () => {
        const { d, opened } = deps([]);
        await pairAndOpenRemoteRow(row(), "  amx-pair://code  ", d);
        expect(d.pair).toHaveBeenCalledWith("amx-pair://code");
        expect(opened.map((o) => o.slice(0, 2))).toEqual([["c-area54", "Posa"]]);
    });
});

describe("the block a remote pane opens with", () => {
    it("names the computer and the agent, carries an agent id no local agent has, and says nothing of driving", () => {
        const meta = remotePaneBlockDef({ computer: "c-area54", agent: "Posa" }, { agentName: "Posa", provider: "claude" }).meta as Record<string, unknown>;
        expect(meta).toMatchObject({ view: "agent", agentId: "remote:c-area54:Posa", "remote:computer": "c-area54", "remote:agent": "Posa", agentName: "Posa", agentProvider: "claude" });
        expect(typeof meta.agentOutputFormat).toBe("string");
        expect(Object.keys(meta).filter((k) => /driv|write|input/i.test(k))).toEqual([]);
    });

    it("leaves the output format to the pane's default when the provider is not known", () => {
        const meta = remotePaneBlockDef({ computer: "c", agent: "a" }).meta as Record<string, unknown>;
        expect(meta.agentOutputFormat).toBeUndefined();
        expect(meta.agentName).toBe("a");
    });
});
