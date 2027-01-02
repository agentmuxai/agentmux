// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { needsCountFromCounts } from "@/app/view/kanban/kanban-counts";
import { needsCountOf } from "@/app/view/kanban/kanban-columns";
import type { KanbanTask } from "@/app/view/kanban/kanban-types";
import type { AccountAvailability } from "@/types/rpc/AccountAvailability";
import { describe, expect, it } from "vitest";
import { taskPanelRows } from "./task-rows";

const task = (num: number, state: string, holder?: { state: string; block_id: string; uid: string }): KanbanTask =>
    ({
        id: `w${num}`,
        title: `Made-up task ${num}`,
        state,
        attempts: 1,
        claimed_by_uid: holder?.uid ?? "",
        holder: holder ?? null,
        updated_at: num * 1000,
        card: { num, board: "main", task_ref: `#${num}`, question: "" },
    }) as unknown as KanbanTask;

const episode = {
    account_id: "a1",
    account_label: "Work",
    state: "limited",
    resets_at_ms: null,
    since_ms: 1,
    agent_ids: ["u3"],
    block_ids: ["b3"],
    tasks: [],
} as unknown as AccountAvailability;

describe("the tasks panel's rows", () => {
    // What srv sends for these: two counted outright, two whose holders can't work, one of which the episode covers.
    const tasks = [
        task(1, "blocked"),
        task(2, "failed"),
        task(3, "claimed", { state: "limited", block_id: "b3", uid: "u3" }),
        task(4, "claimed", { state: "signed_out", block_id: "b4", uid: "u4" }),
    ];
    const counts = {
        needs_by_board: { main: 2 },
        unavailable: [
            { block_id: "b3", uid: "u3", claimed_by_uid: "u3", counts: { main: 1 } },
            { block_id: "b4", uid: "u4", claimed_by_uid: "u4", counts: { main: 1 } },
        ],
    };

    it("are as many as the number on the pill and as the Kanban's Needs you counts", () => {
        for (const episodes of [[], [episode]]) {
            const rows = taskPanelRows(tasks, episodes, 10_000)!;
            expect(rows.length).toBe(needsCountFromCounts(counts, episodes));
            expect(rows.length).toBe(needsCountOf(tasks, episodes) + episodes.length);
        }
    });

    it("leave a task an episode covers to the episode's one row, longest wait first", () => {
        expect(taskPanelRows(tasks, [episode], 10_000)!.map((r) => r.key)).toEqual(["episode:a1", "task:w1", "task:w2", "task:w4"]);
    });

    it("are none when srv sent no tasks, or there is nothing to list", () => {
        expect(taskPanelRows(null, [episode], 10_000)).toBeNull();
        expect(taskPanelRows([], [], 10_000)).toBeNull();
    });
});
