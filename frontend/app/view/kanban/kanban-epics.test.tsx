// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Epics view in the real section, over a fake srv; the board is a stand-in that says which tasks it was given. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    board: null as any,
    epics: [] as any[],
    epicsFail: false,
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        KanbanTaskCommand: async (_c: unknown, req: { id: string }) => ({
            task: (h.board.tasks as any[]).find((t) => t.id === req.id),
            history: [],
        }),
        KanbanListCommand: async (_c: unknown, req: { epics_only?: boolean }) => {
            if (!req.epics_only) return h.board;
            if (h.epicsFail) throw new Error("the epics could not be read: disk I/O error");
            return { epics: h.epics };
        },
        KanbanStageCountsCommand: async () => ({ board: "main", now: 0, stages: [] }),
        IdentityAccountAvailabilityCommand: async () => ({ episodes: [] }),
        ListAgentDefinitionsCommand: async () => [],
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("./kanban-board", () => ({
    useCardDrop: () => () => false,
    KanbanBoard: (p: any) => (
        <>
            <pre class="stub-board">{p.tasks.map((t: any) => t.id).join(" ")}</pre>
            {p.tasks.map((t: any) => (
                <button onClick={() => p.onOpen(t)}>open {t.id}</button>
            ))}
        </>
    ),
}));

import { readBoardNow, resetBoardFollowing } from "./kanban-follow";
import { KanbanSection } from "./kanban-section";

const task = (num: number, board: string) => ({
    id: `w${num}`,
    title: `task ${num}`,
    state: "open",
    target_agent: "",
    target_agent_uid: "",
    claimed_by: "",
    claimed_by_uid: "",
    updated_at: num,
    holder: null,
    card: { num, board, repo: "", question: "", note: "", branch: "", pr_url: "", request_text: "", checklist: [], updated_at: num },
});

beforeEach(() => {
    resetBoardFollowing();
    (globalThis as any).ResizeObserver = class {
        observe() {}
        disconnect() {}
    };
    h.epicsFail = false;
    // One epic with a task on each of two boards, and a task on the shown board that is in none.
    h.board = {
        default_board: "main",
        boards: [],
        tasks: [task(1, "main"), task(2, "main"), task(3, "other")],
        agents: [],
        stamp: 3,
    };
    h.epics = [
        {
            num: 1,
            epic_ref: "E1",
            name: "Move libraries safely",
            goal: "",
            done_when: [],
            owner: "",
            owner_uid: "",
            state: "open",
            done: 0,
            doing: 0,
            todo: 2,
            waiting: 0,
            added_recently: 0,
            task_ids: ["w1", "w3"],
        },
    ];
});
afterEach(cleanup);

const settle = () => new Promise((r) => setTimeout(r, 20));
const shown = () => document.querySelector(".stub-board")?.textContent;

describe("the Epics view", () => {
    it("says a failed read failed, never that there are no epics", async () => {
        h.epicsFail = true;
        render(() => <KanbanSection visible view="epics" />);
        await settle();
        expect(screen.getByRole("alert").textContent).toContain("could not be read");
        expect(screen.queryByText(/No epics yet/)).toBeNull();
    });

    it("shows an opened epic's tasks from every board, and nothing else", async () => {
        (h.epics as any)[0].task_ids = ["w1", "w3", "w9"];
        render(() => <KanbanSection visible />);
        await settle();
        // With an epic, a pane nobody has set opens on Epics.
        fireEvent.click(screen.getByText("Move libraries safely"));
        await settle();
        expect(shown()).toBe("w1 w3");
        // One of its tasks is in no list (finished long ago): the counts hold it, so the view says so.
        expect(screen.getByText("1 finished earlier is not shown")).toBeTruthy();
        // A card from a board the pane doesn't show opens its drawer.
        fireEvent.click(screen.getByText("open w3"));
        await settle();
        expect(document.body.textContent).toContain("task 3");
        fireEvent.click(screen.getByText("All epics"));
        expect(shown()).toBeUndefined();
    });

    it("puts an epic whose agent stopped under Waits on you, and shows a question first", async () => {
        const [stopped, asks] = (h.board as any).tasks;
        Object.assign(stopped, { state: "claimed", claimed_by: "builder" });
        Object.assign(asks, { state: "blocked", card: { ...asks.card, question: "Which library?" } });
        (h.epics as any)[0].task_ids = ["w1", "w2"];
        render(() => <KanbanSection visible />);
        await settle();
        const section = screen.getByRole("region", { name: "Waits on you" });
        expect(section.textContent).toContain("Waits on you: Which library?");
        expect(screen.getByText("Epics · 1 waits on you")).toBeTruthy();
    });

    it("says why a stopped task waits, and leaves a finished epic under way, not counted", async () => {
        const [stopped, done] = (h.board as any).tasks;
        Object.assign(stopped, { state: "claimed", claimed_by: "builder" });
        Object.assign(done, { state: "done" });
        const first = (h.epics as any)[0];
        h.epics = [
            { ...first, task_ids: ["w1"] },
            { ...first, num: 2, epic_ref: "E2", name: "Finished", done: 1, todo: 0, task_ids: ["w2"] },
        ];
        render(() => <KanbanSection visible />);
        await settle();
        expect(screen.getByRole("region", { name: "Waits on you" }).textContent).toContain("agent closed: task 1");
        expect(screen.getByRole("region", { name: "Under way" }).textContent).toContain("All tasks done.");
        expect(screen.getByText("Epics · 1 waits on you")).toBeTruthy();
    });

    it("reads the epics again when a read of the queue moved no task", async () => {
        render(() => <KanbanSection visible />);
        await settle();
        h.epics = [{ ...(h.epics as any)[0], name: "Renamed by an agent" }];
        await readBoardNow();
        await settle();
        expect(screen.getByText("Renamed by an agent")).toBeTruthy();
    });

    it("shows Tasks to a pane last on Epics that is asked for a filter", async () => {
        render(() => <KanbanSection visible view="epics" waits="open" />);
        await settle();
        expect(document.querySelector(".stub-board")).not.toBeNull();
    });
});
