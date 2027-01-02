// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Epics view in the real section, over a fake srv; the board is a stand-in that says which tasks it was given. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    board: null as any,
    epics: [] as any[],
    epicsFail: false,
    // An srv from before epics answers the same request with no `epics` at all.
    old: false,
    epicReads: 0,
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        KanbanTaskCommand: async (_c: unknown, req: { id: string }) => ({
            task: (h.board.tasks as any[]).find((t) => t.id === req.id),
            history: [],
        }),
        KanbanListCommand: async (_c: unknown, req: { epics_only?: boolean }) => {
            if (!req.epics_only) return h.board;
            h.epicReads++;
            if (h.old) return { tasks: [] };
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
    h.old = false;
    h.epicReads = 0;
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
        // One of its tasks is in no list: the epic still holds it, so the view says so.
        expect(screen.getByText("1 not shown here")).toBeTruthy();
        // A card from a board the pane doesn't show opens its drawer.
        fireEvent.click(screen.getByText("open w3"));
        await settle();
        expect(document.body.textContent).toContain("task 3");
        // A card of the board behind the epic, whose drawer would otherwise stay.
        fireEvent.click(screen.getByText("open w1"));
        await settle();
        expect(document.querySelector(".kanban-drawer")).not.toBeNull();
        fireEvent.click(screen.getByText("All epics"));
        expect(shown()).toBeUndefined();
        // The drawer would lie over the list.
        expect(document.querySelector(".kanban-drawer")).toBeNull();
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

    it("keeps an opened epic open when its filter changes, and writes nothing to the pane", async () => {
        const [waits, setWaits] = createSignal("");
        const written = vi.fn(setWaits);
        render(() => <KanbanSection visible view="epics" waits={waits()} onWaits={written} />);
        await settle();
        fireEvent.click(screen.getByText("Move libraries safely"));
        await settle();
        fireEvent.change(screen.getByLabelText("Waits on"), { target: { value: "open" } });
        await settle();
        // The epic's tasks have no pull request, so the filter leaves none of them.
        expect(screen.getByText("All epics")).toBeTruthy();
        expect(shown()).toBe("");
        expect(written).not.toHaveBeenCalled();
        // A filter asked from outside still shows the Tasks view.
        setWaits("open");
        await settle();
        expect(screen.queryByText("All epics")).toBeNull();
    });

    it("keeps what was typed in a new epic and a new task across the two views", async () => {
        render(() => <KanbanSection visible view="epics" />);
        await settle();
        const typed = (label: string) => screen.getByLabelText(label) as HTMLInputElement;
        fireEvent.click(screen.getByText("New epic"));
        fireEvent.input(typed("What is being worked toward"), { target: { value: "Half a name" } });
        fireEvent.click(screen.getByText("Move libraries safely"));
        await settle();
        fireEvent.click(screen.getByText("All epics"));
        expect(typed("What is being worked toward").value).toBe("Half a name");
        fireEvent.click(screen.getByRole("radio", { name: "Tasks" }));
        await settle();
        fireEvent.click(screen.getByText("New task"));
        fireEvent.input(typed("Task title"), { target: { value: "Half a title" } });
        fireEvent.click(screen.getByRole("radio", { name: "Epics" }));
        expect(typed("What is being worked toward").value).toBe("Half a name");
        fireEvent.click(screen.getByRole("radio", { name: "Tasks" }));
        await settle();
        expect(typed("Task title").value).toBe("Half a title");
    });

    it("comes back to the place in the list", async () => {
        render(() => <KanbanSection visible />);
        await settle();
        const list = () => document.querySelector(".kanban-epics") as HTMLElement;
        list().scrollTop = 147;
        fireEvent.scroll(list());
        fireEvent.click(screen.getByText("Move libraries safely"));
        await settle();
        fireEvent.click(screen.getByText("All epics"));
        expect(list().scrollTop).toBe(147);
    });

    it("stops asking an srv that has no epics", async () => {
        h.old = true;
        render(() => <KanbanSection visible />);
        await settle();
        // Reads sent before the first answer are not repeats.
        const asked = h.epicReads;
        expect(asked).toBeGreaterThan(0);
        await readBoardNow();
        await settle();
        expect(h.epicReads).toBe(asked);
    });

    it("shows Tasks to a pane last on Epics that is asked for a filter", async () => {
        render(() => <KanbanSection visible view="epics" waits="open" />);
        await settle();
        expect(document.querySelector(".stub-board")).not.toBeNull();
    });
});
