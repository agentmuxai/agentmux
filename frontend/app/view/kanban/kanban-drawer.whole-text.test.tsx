// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The board's list carries a task's long texts cut to an excerpt (SPEC_KANBAN_PERFORMANCE_2026_12_13.md, section 1);
 * the drawer shows them whole from the task it fetches.
 */
import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListAgentDefinitionsCommand: () => Promise.resolve([]) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/misc-utils", () => ({ openLink: vi.fn() }));

import { KanbanDrawer } from "./kanban-drawer";
import type { KanbanModel } from "./kanban-model";
import type { KanbanTask } from "./kanban-types";

function task(over: Partial<KanbanTask> = {}, card: Partial<KanbanTask["card"]> = {}): KanbanTask {
    return {
        id: "w1",
        title: "A long brief",
        payload: "",
        kind: "",
        target_agent: "",
        target_agent_uid: "",
        priority: 0,
        state: "done",
        claimed_by: "",
        claimed_by_uid: "",
        attempts: 1,
        max_attempts: 3,
        created_by: "operator",
        created_at: 1,
        updated_at: 1,
        result: "",
        holder: null as unknown as KanbanTask["holder"],
        card: {
            num: 12,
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
            ...card,
        },
        ...over,
    };
}

function mount(listed: KanbanTask, whole: KanbanTask) {
    const model = { act: vi.fn(), detail: () => Promise.resolve({ task: whole, events: [] }), board: () => null } as unknown as KanbanModel;
    render(() => (
        <KanbanDrawer model={model} task={listed} agents={[]} now={1000} onClose={() => {}} onOpenAgent={() => {}} onOpenTask={() => {}} />
    ));
}

describe("KanbanDrawer: the long texts", () => {
    afterEach(cleanup);

    it("shows the brief, the answer and what was asked whole once the task is fetched", async () => {
        const listed = task({ payload: "brief excerpt", result: "answer excerpt" }, { request_text: "asked excerpt" });
        const whole = task({ payload: "the whole brief", result: "the whole answer" }, { request_text: "the whole question" });
        mount(listed, whole);
        expect(screen.getByText("brief excerpt")).toBeTruthy();
        expect(await screen.findByText("the whole brief")).toBeTruthy();
        expect(screen.getByText("the whole answer")).toBeTruthy();
        expect(screen.getByText("the whole question")).toBeTruthy();
    });
});
