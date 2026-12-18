// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The palette's task entries (palette-tasks.ts), built from a fixture board:
// the follower subscription is the Kanban's own machinery (its tests cover
// it); here the palette's reading of a board is — board detail, indexed
// words, and opening the card through the executor.

import { beforeEach, describe, expect, it, vi } from "vitest";
import { taskEntries } from "./palette-tasks";
import type { KanbanBoard, KanbanCardFields, KanbanTask } from "@/app/view/kanban/kanban-types";

const h = vi.hoisted(() => ({
    openDestination: vi.fn(async (..._args: unknown[]): Promise<unknown> => ({ outcome: "opened", label: "", blockId: "b1" })),
    showRefusal: vi.fn(),
}));

vi.mock("@/app/view/kanban/kanban-follow", () => ({ followBoard: () => () => {} }));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: h.openDestination }));
vi.mock("@/app/deeplinks/refusal-notice", () => ({ showRefusal: h.showRefusal }));

beforeEach(() => {
    h.openDestination.mockClear();
    h.openDestination.mockResolvedValue({ outcome: "opened", label: "", blockId: "b1" });
    h.showRefusal.mockClear();
});

function card(over: Partial<KanbanCardFields> = {}): KanbanCardFields {
    return {
        num: 12,
        repo: "agentmux",
        branch: "",
        pr_url: "",
        review_required: false,
        checklist: [],
        question: "",
        note: "",
        requested_by: "operator",
        requested_by_kind: "operator",
        request_text: "",
        filed_by: "operator",
        last_reminded_at: null,
        updated_at: 0,
        ...over,
    };
}

function task(over: Partial<KanbanTask> & { cardOver?: Partial<KanbanCardFields> } = {}): KanbanTask {
    const { cardOver, ...rest } = over;
    const base: KanbanTask = {
        id: "w1",
        title: "Fix the stale-site restore loop",
        payload: "",
        kind: "",
        target_agent: "tess",
        target_agent_uid: "",
        priority: 0,
        state: "claimed",
        claimed_by: "tess",
        claimed_by_uid: "",
        attempts: 0,
        max_attempts: 3,
        created_by: "operator",
        created_at: 0,
        updated_at: 0,
        result: "",
        card: card(cardOver),
        holder: null,
    };
    return Object.assign(base, rest);
}

const board: KanbanBoard = {
    tasks: [
        task(),
        task({
            id: "w2",
            title: "Write the release notes",
            state: "open",
            target_agent: "",
            claimed_by: "",
            cardOver: { num: 3, board: "work", board_id: "b2", task_ref: "work#3" },
        }),
        task({ id: "w3", title: "", cardOver: { num: 9 } }),
    ],
    agents: [],
    boards: [
        { id: "b1", slug: "main", name: "Main", tier: "local", readable: true, agents: [], default: true, archived: false, open: 2, total: 3 },
        { id: "b2", slug: "work", name: "Work board", tier: "local", readable: true, agents: [], default: false, archived: false, open: 1, total: 1 },
    ],
    stamp: 1,
    now: 2,
};

describe("task entries", () => {
    it("names one entry per task: title as the label, its board as the detail", () => {
        const entries = taskEntries(board);
        expect(entries.map((e) => e.label)).toEqual(["Fix the stale-site restore loop", "Write the release notes", "#9"]);
        expect(entries[1].detail).toBe("Work board");
        expect(entries[0].category).toBe("Tasks");
    });

    it("indexes the number, ref, state and agents' names — not the payload", () => {
        const [entry] = taskEntries({ ...board, tasks: [task({ payload: "secret body text", target_agent_name: "Tess" })] });
        expect(entry.id).toBe("task:12");
        expect(entry.keywords).toContain("#12");
        expect(entry.keywords).toContain("claimed");
        expect(entry.keywords).toContain("Tess");
        expect(entry.keywords).not.toContain("secret body text");
    });

    it("choosing a task opens the Kanban at its board with the card marked", async () => {
        const entry = taskEntries(board)[1];
        await entry.execute({ forceNew: false });
        expect(h.openDestination).toHaveBeenCalledWith(
            { view: "kanban", place: "board-task", values: { board: "work", task: "3" } },
            { source: { kind: "person", via: "palette" } },
        );
    });

    it("a task with no board slug opens by number alone", async () => {
        const [entry] = taskEntries({ ...board, tasks: [task()] });
        await entry.execute({ forceNew: false });
        expect(h.openDestination).toHaveBeenCalledWith(
            { view: "kanban", place: "task", values: { task: "12" } },
            { source: { kind: "person", via: "palette" } },
        );
    });

    it("a refused open is shown with the task's title, not dropped", async () => {
        const refused = { outcome: "refused", label: "", reason: { code: "not_allowed", text: "No." } };
        h.openDestination.mockResolvedValueOnce(refused);
        await taskEntries(board)[0].execute({ forceNew: false });
        expect(h.showRefusal).toHaveBeenCalledWith(refused, "Fix the stale-site restore loop");
    });

    it("no board yet (or an empty one) names no entries", () => {
        expect(taskEntries(null)).toEqual([]);
        expect(taskEntries({ ...board, tasks: [] })).toEqual([]);
    });
});
