// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { KanbanTask } from "../kanban/kanban-types";
import type { AtlasAgent } from "./atlas-graph";
import { NODE_H, nodeHeight } from "./atlas-layout";
import { linesOf, nodeHeights, nodeTasksOf as listsOf, showTaskLines, TASK_LINES_MIN_K } from "./atlas-node-tasks";
import type { PeerTasks } from "./atlas-peer-tasks";
import { MAX_NODE_TASKS } from "./atlas-work";

const nodeTasksOf = (agents: readonly AtlasAgent[], tasks: readonly KanbanTask[], peers: PeerTasks = new Map()) => listsOf(agents, tasks, peers);

function agent(name: string, over: Partial<AtlasAgent> = {}): AtlasAgent {
    return {
        key: `local/${name}`,
        name,
        provider: null,
        state: "working",
        line: null,
        machine: "local",
        agentId: `uid-${name}`,
        seat: null,
        contextTokens: null,
        currentTool: null,
        blockId: `b-${name}`,
        runtimeId: null,
        remote: false,
        stale: false,
        ...over,
    };
}

function held(num: number, block: string): KanbanTask {
    return {
        title: `Task ${num}`,
        state: "claimed",
        updated_at: num,
        priority: 0,
        target_agent: "",
        target_agent_uid: "",
        card: { num, pr_url: "" },
        holder: { name: "x", block_id: block, state: "working" },
    } as unknown as KanbanTask;
}

describe("what the nodes list", () => {
    it("lists the tasks of each of this instance's agents, by node key, and nothing for one with none", () => {
        const tasks = [held(1, "b-ann"), held(2, "b-ann"), held(3, "b-bob")];
        const got = nodeTasksOf([agent("ann"), agent("bob"), agent("cy")], tasks);
        expect([...got.keys()]).toEqual(["local/ann", "local/bob"]);
        expect(got.get("local/ann")!.shown.map((t) => t.num)).toEqual([2, 1]);
    });

    it("lists none of this board's tasks for an agent of another instance, whose tasks are on its machine's board", () => {
        const remote = agent("ann", { remote: true, blockId: null });
        expect(nodeTasksOf([remote], [held(1, "b-ann")]).size).toBe(0);
    });

    it("lists what its own computer says for an agent of another one, capped as a local agent's, also with no task on this board", () => {
        const task = (num: number) => ({ num, title: `T${num}`, pr: null, column: "progress" as const, held: true, elsewhere: true });
        const peers: PeerTasks = new Map([["lab", new Map([["ann", { total: 9, tasks: [1, 2, 3, 4, 5, 6].map(task) }]])]]);
        const got = nodeTasksOf([agent("Ann", { remote: true, blockId: null, machine: "lab" }), agent("ann")], [], peers);
        expect([...got.keys()]).toEqual(["local/Ann"]);
        const list = got.get("local/Ann")!;
        expect([list.shown.map((t) => t.num), list.more, list.total]).toEqual([[1, 2, 3], 9 - MAX_NODE_TASKS, 9]);
    });

    it("lists none when the board has not come", () => {
        expect(nodeTasksOf([agent("ann")], []).size).toBe(0);
    });

    it("makes a node tall for its lines, and one more for the line that counts the rest", () => {
        const few = nodeTasksOf([agent("ann")], [held(1, "b-ann"), held(2, "b-ann")]).get("local/ann")!;
        expect(linesOf(few)).toBe(2);
        const many = nodeTasksOf(
            [agent("ann")],
            Array.from({ length: MAX_NODE_TASKS + 2 }, (_, i) => held(i + 1, "b-ann"))
        ).get("local/ann")!;
        expect(linesOf(many)).toBe(MAX_NODE_TASKS + 1);
        expect(nodeHeights(new Map([["local/ann", many]])).get("local/ann")).toBe(nodeHeight(MAX_NODE_TASKS + 1));
        expect(nodeHeight(MAX_NODE_TASKS + 1)).toBeGreaterThan(NODE_H);
    });
});

describe("when the nodes list their tasks", () => {
    it("does when the fitted map with the lines is read at the least scale or more", () => {
        expect(showTaskLines(true, false, 0.3)).toBe(true);
    });

    it("does not in a busy map's fitted view, which says only how many", () => {
        expect(showTaskLines(false, false, 0.6)).toBe(false);
        expect(showTaskLines(false, false, 1.5)).toBe(false);
    });

    it("does once the person has zoomed in to the least scale, and stops when they zoom out", () => {
        expect(showTaskLines(false, true, TASK_LINES_MIN_K)).toBe(true);
        expect(showTaskLines(false, true, TASK_LINES_MIN_K - 0.01)).toBe(false);
    });
});
