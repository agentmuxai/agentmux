// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SharedAtlas } from "@/types/rpc/SharedAtlas";

const h = vi.hoisted(() => ({ sent: [] as unknown[] }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        PeopleAtlasPublishCommand: async (_c: unknown, data: unknown) => {
            h.sent.push(data);
        },
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
import { buildAtlasGraph, type AtlasAgent, type AtlasMachine } from "./atlas-graph";
import { agentRef, hostRef, PUBLISH_HEARTBEAT_MS, PUBLISH_MIN_GAP_MS, redactAtlasGraph, sameSharedAtlas, useAtlasSharePublish } from "./atlas-share";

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

    it("keeps a further lead's line as its own kind, after the reports-to lines", () => {
        const g = graph();
        g.alsoEdges.push({ from: "far", to: "worker", kind: "also_lead" });
        expect(redactAtlasGraph(g).edges).toEqual([
            { from: "lead", to: "worker", kind: "spawned" },
            { from: "far", to: "worker", kind: "also_lead" },
        ]);
    });

    it("names an agent of this computer by its uid, and gives one of another computer no ref", () => {
        const out = redactAtlasGraph(graph());
        expect(out.agents.find((a) => a.key === "lead")?.ref).toBe(agentRef("uid-lead"));
        expect(out.agents.find((a) => a.key === "far")?.ref).toBeUndefined();
    });
});

const atlasOf = (n: number): SharedAtlas => ({ hosts: [], agents: [{ key: "a", name: "a" + n, state: "working", host: "host:local" }], edges: [] });

describe("reporting the map to srv", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        h.sent.length = 0;
    });
    afterEach(() => vi.useRealTimers());

    it("counts a change the copy drops as no change", () => {
        const later = graph();
        Object.assign(later.regions[0].shown[0], { line: "another line", contextTokens: 1, currentTool: "Read" });
        expect(sameSharedAtlas(redactAtlasGraph(graph()), redactAtlasGraph(later))).toBe(true);
        later.regions[0].shown[0].state = "waiting";
        expect(sameSharedAtlas(redactAtlasGraph(graph()), redactAtlasGraph(later))).toBe(false);
        expect(sameSharedAtlas(atlasOf(1), atlasOf(2))).toBe(false);
    });

    it("reports at once, then at most every gap, even while the map never stops changing", async () => {
        const [atlas, setAtlas] = createSignal(atlasOf(0));
        const dispose = createRoot((d) => {
            useAtlasSharePublish(atlas);
            return d;
        });
        await vi.advanceTimersByTimeAsync(1);
        expect(h.sent).toHaveLength(1);
        // A change every 500 ms for ten seconds: a trailing debounce would send nothing more.
        for (let i = 1; i <= 20; i++) {
            setAtlas(atlasOf(i));
            await vi.advanceTimersByTimeAsync(500);
        }
        expect(h.sent.length).toBeGreaterThanOrEqual(1 + Math.floor(10_000 / PUBLISH_MIN_GAP_MS) - 1);
        expect(h.sent.length).toBeLessThanOrEqual(1 + Math.ceil(10_000 / PUBLISH_MIN_GAP_MS));
        expect((h.sent.at(-1) as { atlas: SharedAtlas }).atlas.agents[0].name).toMatch(/^a(19|20)$/);
        dispose();
    });

    it("reports an unchanged map again every minute, and stops when the pane goes", async () => {
        const dispose = createRoot((d) => {
            useAtlasSharePublish(() => atlasOf(0));
            return d;
        });
        await vi.advanceTimersByTimeAsync(1);
        expect(h.sent).toHaveLength(1);
        await vi.advanceTimersByTimeAsync(PUBLISH_HEARTBEAT_MS * 3);
        expect(h.sent).toHaveLength(4);
        dispose();
        await vi.advanceTimersByTimeAsync(PUBLISH_HEARTBEAT_MS * 2);
        expect(h.sent).toHaveLength(4);
    });
});
