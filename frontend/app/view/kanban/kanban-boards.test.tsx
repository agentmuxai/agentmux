// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import { KanbanBoardsPanel, agentChoices, agentEntries } from "./kanban-boards-panel";
import type { KanbanSectionState } from "./kanban-section-state";
import { moveEntries } from "./kanban-board-picker";
import {
    boardSlugOf,
    defaultSlugOf,
    needsByBoard,
    refOf,
    resolveBoard,
    secondsLeft,
    taskForOpenRequestAnywhere,
    tasksOnLiveBoards,
    tierOf,
    viewOfBoard,
} from "./kanban-boards";
import type { KanbanBoard, KanbanBoardInfo } from "./kanban-types";

const info = (slug: string, more: Partial<KanbanBoardInfo> = {}): KanbanBoardInfo => ({
    id: `id-${slug}`,
    slug,
    name: slug.toUpperCase(),
    tier: "local",
    readable: false,
    agents: [],
    default: false,
    archived: false,
    open: 0,
    total: 0,
    ...more,
});

const task = (id: string, board: string | undefined, state = "open", num = 1) => ({
    id,
    state,
    title: id,
    kind: "",
    card: { num, board, task_ref: board && board !== "main" ? `${board}#${num}` : `#${num}` },
});

const raw = (extra: Partial<KanbanBoard> = {}): KanbanBoard =>
    ({
        tasks: [task("a", "main", "blocked"), task("b", "work", "blocked", 2), task("c", "work", "open", 3), task("d", "old", "failed", 4)],
        agents: [],
        boards: [info("main", { default: true }), info("work"), info("old", { archived: true })],
        board: "all",
        default_board: "main",
        stamp: 1,
        now: 1,
        ...extra,
    }) as unknown as KanbanBoard;

describe("which board the pane shows", () => {
    it("shows the selected board's tasks and keeps every board's info", () => {
        const view = viewOfBoard(raw(), "work")!;
        expect(view.tasks.map((t) => t.id)).toEqual(["b", "c"]);
        expect(view.board).toBe("work");
        expect(view.boards).toHaveLength(3);
    });

    it("shows the default board when none is selected, or the selected one is gone", () => {
        expect(viewOfBoard(raw(), null)!.tasks.map((t) => t.id)).toEqual(["a"]);
        expect(viewOfBoard(raw(), "deleted")!.board).toBe("main");
        expect(resolveBoard(raw().boards!, "work", "main")).toBe("work");
    });

    it("takes the default from srv, and puts a task with no board on it", () => {
        expect(defaultSlugOf(raw({ default_board: "work" }))).toBe("work");
        expect(defaultSlugOf(raw({ default_board: undefined }))).toBe("main");
        expect(defaultSlugOf({ tasks: [], agents: [] } as unknown as KanbanBoard)).toBe("main");
        const old = viewOfBoard({ tasks: [task("x", undefined)], agents: [], stamp: 1, now: 1 } as unknown as KanbanBoard, null)!;
        expect(old.tasks).toHaveLength(1);
        expect(boardSlugOf(task("x", undefined) as never, "main")).toBe("main");
    });

    it("shows nothing before the first answer", () => {
        expect(viewOfBoard(null, "work")).toBeNull();
    });
});

describe("what waits for the operator", () => {
    it("counts each board's own, and the title counts the boards that aren't archived", () => {
        expect(needsByBoard(raw())).toEqual({ main: 1, work: 1, old: 1 });
        expect(tasksOnLiveBoards(raw()).map((t) => t.id)).toEqual(["a", "b", "c"]);
    });
});

describe("how a task is named", () => {
    it("is #n on the default board and slug#n elsewhere", () => {
        expect(refOf(task("a", "main") as never)).toBe("#1");
        expect(refOf(task("b", "work", "open", 2) as never)).toBe("work#2");
        expect(refOf({ card: { num: 7 } } as never)).toBe("#7");
    });
});

describe("the picker and the panel", () => {
    it("move to board lists the live boards the task isn't on", () => {
        const picked: string[] = [];
        const entries = moveEntries(raw().boards!, "main", (b) => picked.push(b.slug));
        expect(entries.map((e) => e.label)).toEqual(["WORK"]);
        entries[0].onSelect?.();
        expect(picked).toEqual(["work"]);
    });

    it("limits a board to the agents ticked, and All agents clears the list", () => {
        const seen: string[][] = [];
        const running = [{ name: "Zed" }, { name: "Amy" }];
        const entries = agentEntries(agentChoices(running, ["Amy", "Gone"]), ["Amy"], (a) => seen.push(a));
        expect(entries.filter((e) => !e.divider).map((e) => [e.label, e.checked])).toEqual([
            ["All agents", false],
            ["Amy", true],
            ["Gone", false],
            ["Zed", false],
        ]);
        entries[0].onSelect?.();
        entries.find((e) => e.label === "Zed")!.onSelect?.();
        entries.find((e) => e.label === "Amy")!.onSelect?.();
        expect(seen).toEqual([[], ["Amy", "Zed"], []]);
    });

    it("stores an agent's uid, shows its name, and reads a name saved earlier as the same agent", () => {
        const running = [
            { name: "Opaz", uid: "def-opaz" },
            { name: "Tess", uid: "def-tess", display: "Tess" },
        ];
        const saved = ["opaz", "def-tess", "def-gone"];
        const choices = agentChoices(running, saved, { "def-gone": "Gil" });
        expect(choices.map((c) => [c.label, c.value])).toEqual([
            ["Gil", "def-gone"],
            ["Opaz", "def-opaz"],
            ["Tess", "def-tess"],
        ]);
        const seen: string[][] = [];
        const rows = (ticked: string[]) => agentEntries(choices, ticked, (a) => seen.push(a)).filter((e) => e.type === "checkbox");
        expect(rows(saved).map((e) => e.checked)).toEqual([true, true, true]);
        // Unticking removes the name saved earlier; ticking again stores the uid.
        rows(saved)[1].onSelect?.();
        rows(["def-tess"])[1].onSelect?.();
        expect(seen).toEqual([
            ["def-tess", "def-gone"],
            ["def-tess", "def-opaz"],
        ]);
    });

    it("counts a delete down to zero and names the tier", () => {
        expect(secondsLeft(10_000, 4_500)).toBe(6);
        expect(secondsLeft(10_000, 20_000)).toBe(0);
        expect(secondsLeft(null, 1)).toBe(0);
        expect(tierOf("local").label).toBe("This machine only");
        expect(tierOf("lan").icon).toBe("network-wired");
    });
});

describe("the boards panel keeps a row mounted while its counts change", () => {
    afterEach(cleanup);

    it("keeps the name being typed and sends no edit when the board's task count changes", () => {
        const [boards, setBoards] = createSignal([info("work", { name: "Work", open: 1, total: 2 })]);
        const act = vi.fn(async () => null);
        const s = {
            model: { act },
            boards,
            agents: () => [],
            managing: () => "boards",
            visible: () => true,
            selectBoard: () => {},
            setManaging: () => {},
        } as unknown as KanbanSectionState;
        const { container } = render(() => <KanbanBoardsPanel s={s} />);
        const input = container.querySelector<HTMLInputElement>('[data-testid="kanban-boards-row-work"] input')!;
        input.focus();
        fireEvent.input(input, { target: { value: "Renamed" } });
        // A task was filed on the board: its counts change, so srv sends a new board object with the same id.
        setBoards([info("work", { name: "Work", open: 2, total: 3 })]);
        expect(input.value).toBe("Renamed");
        expect(input.isConnected).toBe(true);
        expect(act).not.toHaveBeenCalled();
        // The other fields of the row still follow the fresh board.
        expect(container.textContent).toContain("2 open · 3 in all");
    });
});

describe("a request to open a task", () => {
    it("finds it on any board, by id, by ref, or by number on the default board", () => {
        const r = raw();
        expect(taskForOpenRequestAnywhere(r, "c")?.id).toBe("c");
        expect(taskForOpenRequestAnywhere(r, "work#3")?.id).toBe("c");
        // A bare number is the default board's, even when another board has a task with that number.
        expect(taskForOpenRequestAnywhere(r, "1")?.id).toBe("a");
        expect(taskForOpenRequestAnywhere(r, "#1")?.id).toBe("a");
        expect(taskForOpenRequestAnywhere(r, "99")).toBeUndefined();
        expect(taskForOpenRequestAnywhere(null, "1")).toBeUndefined();
    });
});
