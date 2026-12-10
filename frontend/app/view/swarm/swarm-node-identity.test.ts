// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A Swarm row keeps its node object when nothing it shows changed, so a fleet
 * rebuild for one agent's event does not re-run every other row's memos and
 * effects (#49720). The comparison must see the whole row, or a row would keep
 * stale data; these cover the shapes `buildTree` puts in a node.
 */

import { describe, expect, it } from "vitest";
import type { BackgroundTaskView } from "@/types/rpc/BackgroundTaskView";
import type { AgentTreeNode } from "./swarm-model";
import { sameAgentNode, stableAgentTree } from "./swarm-node-identity";

function task(id: string, label: string): BackgroundTaskView {
    return {
        id,
        block_id: "a",
        label,
        pid: null,
        started_at_ms: 1,
        status: "running",
        last_seen_ms: 2,
        ended_at_ms: null,
        owner_tool_use_id: null,
    };
}

function node(over: Partial<AgentTreeNode> = {}): AgentTreeNode {
    return {
        blockId: "a",
        agentName: "A",
        agentProvider: null,
        activitySummary: null,
        line: { text: "working", source: "heuristic" },
        contextTokens: null,
        agentStatus: "idle",
        agentToolRows: [],
        workflowRows: [],
        shellRows: [],
        cronRows: [],
        todoRows: [],
        todosTruncated: 0,
        todosPartial: false,
        currentTool: null,
        backgroundTasks: { own: [], bySubagent: new Map() },
        ...over,
    };
}

describe("sameAgentNode", () => {
    it("is true for the same row built twice", () => {
        expect(sameAgentNode(node(), node())).toBe(true);
    });

    it("sees a changed checklist, a changed line and a changed status", () => {
        const todos = [{ text: "run the tests", status: "in_progress" }];
        expect(sameAgentNode(node({ todoRows: todos }), node({ todoRows: [...todos] }))).toBe(true);
        expect(sameAgentNode(node(), node({ todoRows: todos }))).toBe(false);
        expect(sameAgentNode(node(), node({ agentStatus: "running" }))).toBe(false);
        expect(sameAgentNode(node(), node({ line: { text: "Compiling", source: "declared" } }))).toBe(false);
        expect(sameAgentNode(node(), node({ currentTool: "Bash" }))).toBe(false);
    });

    it("sees a changed background task, in the agent's own list and under a subagent", () => {
        const own = (label: string) => node({ backgroundTasks: { own: [task("1", label)], bySubagent: new Map() } });
        expect(sameAgentNode(own("build"), own("build"))).toBe(true);
        expect(sameAgentNode(own("build"), own("compile"))).toBe(false);

        const under = (label: string) =>
            node({ backgroundTasks: { own: [], bySubagent: new Map([["t1", [task("2", label)]]]) } });
        expect(sameAgentNode(under("test"), under("test"))).toBe(true);
        expect(sameAgentNode(under("test"), under("lint"))).toBe(false);
        expect(sameAgentNode(under("test"), node())).toBe(false);
    });

    it("treats a kind of value it cannot see into as changed, so the row rebuilds", () => {
        const withSet = (value: number) => ({ ...node(), extra: new Set([value]) }) as unknown as AgentTreeNode;
        expect(sameAgentNode(withSet(1), withSet(1))).toBe(false);
    });
});

describe("stableAgentTree", () => {
    it("keeps the row object of an unchanged agent and replaces only the changed one", () => {
        const a = node({ blockId: "a" });
        const b = node({ blockId: "b", agentName: "B" });
        const bChanged = node({ blockId: "b", agentName: "B", agentStatus: "running" });

        const out = stableAgentTree([a, b], [node({ blockId: "a" }), bChanged]);

        expect(out[0]).toBe(a);
        expect(out[1]).toBe(bChanged);
    });

    it("follows a row that moves, matching by identity rather than position", () => {
        const a = node({ blockId: "a" });
        const b = node({ blockId: "b", agentName: "B" });

        const out = stableAgentTree([a, b], [node({ blockId: "b", agentName: "B" }), node({ blockId: "a" })]);

        expect(out[0]).toBe(b);
        expect(out[1]).toBe(a);
    });

    it("gives a row with no previous entry the new object, and drops one that left", () => {
        const a = node({ blockId: "a" });
        const fresh = [node({ blockId: "a" })];
        const joined = [node({ blockId: "a" }), node({ blockId: "b", agentName: "B" })];
        expect(stableAgentTree([], fresh)).toBe(fresh);
        expect(stableAgentTree([a], joined)[0]).toBe(a);
        expect(stableAgentTree([a], joined)).toHaveLength(2);
    });
});
