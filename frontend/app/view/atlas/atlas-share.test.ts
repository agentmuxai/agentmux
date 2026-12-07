// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { buildAtlasGraph, type AtlasAgent, type AtlasMachine } from "./atlas-graph";
import { agentRef, hostRef, redactAtlasGraph } from "./atlas-share";

const machine = (key: string, title: string): AtlasMachine => ({ key, title, badge: "LAN", platform: "linux", stale: false, seenAtMs: 1 });

function agent(key: string, over: Partial<AtlasAgent> = {}): AtlasAgent {
    return {
        key,
        name: key,
        provider: "claude",
        state: "working",
        line: "Fixing the secret-token rotation in prod",
        machine: "local",
        agentId: `uid-${key}`,
        route: `route-${key}`,
        seat: null,
        contextTokens: 91234,
        currentTool: "Bash: rm -rf /tmp/private",
        blockId: `block-${key}`,
        runtimeId: `rt-${key}`,
        remote: false,
        stale: false,
        spend: { spent: 12.5, cap: 40 },
        account: { id: "acct-private", label: "Personal Max" },
        container: { name: "box-private", state: "running", image: "private/img:1", sinceMs: 5 },
        ...over,
    };
}

const graph = () =>
    buildAtlasGraph(
        [machine("local", "narko"), machine("lan:starpower", "starpower")],
        [
            agent("lead"),
            agent("worker", { seat: { role: "worker", qualifier: "spawned", lead: { id: "uid-lead", name: "lead" } as NonNullable<AtlasAgent["seat"]>["lead"], area: null } }),
            agent("gone", { state: "stopped" }),
            agent("far", { machine: "lan:starpower", remote: true, agentId: "synthetic-1" }),
        ],
        { orphans: [{ key: "orph", machine: "local", name: "orphan-box", state: "running", image: "x/y:1", sinceMs: 1 }] }
    );

describe("the map handed on to another person", () => {
    it("holds names, states, hosts and lines, and no other field of an agent", () => {
        const out = redactAtlasGraph(graph());
        const text = JSON.stringify(out);
        for (const secret of ["secret-token", "rm -rf", "91234", "block-", "rt-", "route-", "acct-private", "Personal Max", "box-private", "private/img", "orphan-box", "spend", "claude"]) {
            expect(text, secret).not.toContain(secret);
        }
        expect(out.agents.map((a) => [a.key, a.name, a.state, a.host])).toEqual([
            ["lead", "lead", "working", hostRef("local")],
            ["worker", "worker", "working", hostRef("local")],
            ["gone", "gone", "stopped", hostRef("local")],
            ["far", "far", "working", hostRef("lan:starpower")],
        ]);
        expect(out.hosts.map((h) => [h.ref, h.title, h.platform, h.stale])).toEqual([
            [hostRef("local"), "narko", "linux", false],
            [hostRef("lan:starpower"), "starpower", "linux", false],
        ]);
        expect(Object.keys(out.agents[0]).sort()).toEqual(["host", "key", "name", "ref", "state"]);
    });

    it("keeps the line from a lead to the agent that reports to it", () => {
        expect(redactAtlasGraph(graph()).edges).toEqual([{ from: "lead", to: "worker", kind: "spawned" }]);
    });

    it("names an agent of this computer by its uid, and gives one of another computer no ref", () => {
        const out = redactAtlasGraph(graph());
        expect(out.agents.find((a) => a.key === "lead")?.ref).toBe(agentRef("uid-lead"));
        expect(out.agents.find((a) => a.key === "far")?.ref).toBeUndefined();
    });
});
