// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A task's gate marks in the drawer: what each gate said, who marked it, and a fresh read when a mark names this task. */
import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const events = vi.hoisted(() => ({ gate: [] as ((e: { task: string }) => void)[] }));

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListAgentDefinitionsCommand: () => Promise.resolve([]) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, run: (e: { task: string }) => void) => {
        if (event === "factory:gate") events.gate.push(run);
        return () => {};
    },
}));
vi.mock("@/app/store/misc-utils", () => ({ openLink: vi.fn() }));

import { KanbanDrawer } from "./kanban-drawer";
import type { KanbanModel } from "./kanban-model";
import type { KanbanTask, KanbanTaskDetail, KanbanTaskGateMark } from "./kanban-types";

const task = {
    id: "w1",
    title: "Ship it",
    payload: "do it",
    kind: "",
    target_agent: "",
    target_agent_uid: "",
    priority: 0,
    state: "open",
    claimed_by: "",
    claimed_by_uid: "",
    attempts: 0,
    max_attempts: 3,
    created_by: "operator",
    created_at: 1,
    updated_at: 1,
    result: "",
    card: {
        num: 12,
        task_ref: "#12",
        repo: "",
        branch: "",
        pr_url: "",
        review_required: false,
        checklist: [],
        question: "",
        note: "",
        requested_by: "",
        requested_by_kind: "operator",
        request_text: "",
        filed_by: "",
        updated_at: 1,
    },
} as unknown as KanbanTask;

function mount(marks: KanbanTaskGateMark[] | undefined) {
    const detail = vi.fn(() => Promise.resolve({ task, events: [], gate_marks: marks } as KanbanTaskDetail));
    const model = { act: vi.fn(), detail, board: () => null } as unknown as KanbanModel;
    const view = render(() => (
        <KanbanDrawer model={model} task={task} agents={[]} now={3_600_000} onClose={() => {}} onOpenAgent={() => {}} onOpenTask={() => {}} />
    ));
    return { detail, view };
}

describe("KanbanDrawer: gate marks", () => {
    beforeEach(() => {
        events.gate = [];
    });
    afterEach(cleanup);

    it("lists each gate's mark with who made it, a person's quote and the note", async () => {
        const { view } = mount([
            { gate: "operator-word", label: "word", task: "#12", state: "passed", effect: "passed", by: "Rafe", at: 0, quote: { person: "Sam", text: "ship it", at: 0 } },
            { gate: "draft-read", label: "Draft read", task: "#12", state: "failed", effect: "failed", by: "Posa", at: 0, note: "two dead links" },
        ]);
        await screen.findByText("Gate marks");
        const lines = [...view.container.querySelectorAll("[data-gate-mark]")].map((li) => li.textContent);
        // A built-in gate is named by the app's own words, another by its graph's.
        expect(lines[0]).toContain("Your word · passed · Rafe, ");
        expect(lines[0]).toContain("ship it");
        expect(lines[0]).toContain("Sam");
        expect(lines[1]).toContain("Draft read · failed · Posa, ");
        expect(lines[1]).toContain("two dead links");
    });

    it("says an unquoted pass for a person's gate is only the agent's word", async () => {
        mount([{ gate: "operator-word", label: "word", task: "#12", state: "passed", effect: "passed_unattested", by: "Rafe", at: 0 }]);
        await screen.findByText(/an agent says the person approved; no quote/);
    });

    it("has no section for a task with no marks", async () => {
        const { detail } = mount(undefined);
        await waitFor(() => expect(detail).toHaveBeenCalled());
        expect(screen.queryByText("Gate marks")).toBeNull();
    });

    it("reads the task again when a mark names it, and not for another task's", async () => {
        const { detail } = mount([]);
        await waitFor(() => expect(detail).toHaveBeenCalledTimes(1));
        for (const run of events.gate) run({ task: "#13" });
        await Promise.resolve();
        expect(detail).toHaveBeenCalledTimes(1);
        for (const run of events.gate) run({ task: "#12" });
        await waitFor(() => expect(detail).toHaveBeenCalledTimes(2));
    });
});
