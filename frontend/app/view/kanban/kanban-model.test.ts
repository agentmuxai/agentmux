// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

import { keepUnchanged, taskForOpenRequest } from "./kanban-model";
import type { KanbanBoard } from "./kanban-types";

const board = (titles: string[], state = "idle"): KanbanBoard =>
    ({
        tasks: titles.map((title, i) => ({ id: `w${i}`, title, card: { num: i } })),
        agents: [{ name: "A", block_id: "b1", state }],
        stamp: 1,
        now: 1,
    }) as unknown as KanbanBoard;

describe("a refresh keeps what didn't change", () => {
    it("reuses an unchanged task or agent object and takes a changed one", () => {
        const prev = board(["one", "two"]);
        const next = keepUnchanged(prev, board(["one", "two, renamed"], "working"));
        expect(next.tasks[0]).toBe(prev.tasks[0]);
        expect(next.tasks[1]).not.toBe(prev.tasks[1]);
        expect(next.tasks[1].title).toBe("two, renamed");
        expect(next.agents[0]).not.toBe(prev.agents[0]);
        expect(keepUnchanged(next, board(["one", "two, renamed"], "working")).agents[0]).toBe(next.agents[0]);
    });

    it("compares tasks by their row version, without serializing them, when srv sends one", () => {
        const versioned = (title: string, v: string): KanbanBoard => {
            const b = board([title]);
            b.tasks[0].v = v;
            return b;
        };
        const prev = versioned("one", "a1");
        const stringify = vi.spyOn(JSON, "stringify");
        try {
            const same = keepUnchanged(prev, versioned("one", "a1"));
            const changed = keepUnchanged(prev, versioned("one", "b2"));
            const taskCalls = stringify.mock.calls.filter(([x]) => (x as { id?: string })?.id === "w0");
            expect(taskCalls).toHaveLength(0);
            expect(same.tasks[0]).toBe(prev.tasks[0]);
            expect(changed.tasks[0]).not.toBe(prev.tasks[0]);
        } finally {
            stringify.mockRestore();
        }
    });

    it("takes the new board whole the first time", () => {
        const b = board(["one"]);
        expect(keepUnchanged(null, b)).toBe(b);
    });
});


describe("a request to open a task", () => {
    it("names it by id or by the number the operator sees", () => {
        const { tasks } = board(["one", "two"]);
        expect(taskForOpenRequest(tasks, "w1")?.title).toBe("two");
        expect(taskForOpenRequest(tasks, "1")?.title).toBe("two");
        expect(taskForOpenRequest(tasks, "7")).toBeUndefined();
    });
});
