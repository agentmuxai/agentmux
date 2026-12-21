// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban sections' sort control (SPEC_KANBAN_SECTION_SORT_2026_12_20.md): where the button sits, what
// its menu offers and how a pick changes the section, the narrow head that must not fold, the collapsed
// strip without one, and a waiting task dropped into a sorted group.

import { cleanup, fireEvent, render, screen, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { targets } = vi.hoisted(() => ({
    targets: [] as {
        element: HTMLElement;
        canDrop: (a: { source: { data: Record<string, unknown> } }) => boolean;
        onDragEnter: () => void;
        onDragLeave: () => void;
        onDrop: (a: { source: { data: Record<string, unknown> } }) => void;
    }[],
}));
vi.mock("@atlaskit/pragmatic-drag-and-drop/element/adapter", () => ({
    dropTargetForElements: (cfg: (typeof targets)[number]) => {
        targets.push(cfg);
        return () => {
            const i = targets.indexOf(cfg);
            if (i >= 0) targets.splice(i, 1);
        };
    },
}));

vi.mock("./kanban-card", () => ({
    AgentChip: (p: { name: string }) => <span class="stub-chip">{p.name}</span>,
    KanbanCard: (p: { task: KanbanTask }) => <div data-testid={`card-${p.task.id}`} />,
    UntrackedCard: () => null,
    agentStateWords: (s: string) => s,
}));

import { kanbanCardItemType } from "@/app/drag/drag-types";
import { KanbanBoard } from "./kanban-board";
import type { ColumnId } from "./kanban-columns";
import type { KanbanModel } from "./kanban-model";
import type { SortChoice } from "./kanban-sort";
import type { KanbanTask } from "./kanban-types";

const NOW = 100_000_000;

function task(
    id: string,
    state: KanbanTask["state"],
    over: Omit<Partial<KanbanTask>, "card"> & { card?: Partial<KanbanTask["card"]> } = {}
): KanbanTask {
    const { card, ...rest } = over;
    return {
        id,
        title: id,
        payload: "",
        kind: "",
        target_agent: "",
        target_agent_uid: "",
        priority: 0,
        state,
        claimed_by: "",
        claimed_by_uid: "",
        attempts: 0,
        max_attempts: 3,
        created_by: "operator",
        created_at: 1000,
        updated_at: 1000,
        result: "",
        holder: null,
        card: {
            num: 1,
            repo: "",
            branch: "",
            pr_url: "",
            review_required: false,
            checklist: [],
            question: "",
            note: "",
            requested_by: "",
            requested_by_kind: "",
            request_text: "",
            filed_by: "",
            updated_at: 1000,
            after: [],
            ...card,
        },
        ...rest,
    } as unknown as KanbanTask;
}

const dragged = (id: string) => ({ source: { data: { type: kanbanCardItemType, id } } });
const column = (label: string) => screen.getByRole("region", { name: label });
const head = (label: string) => column(label).querySelector(".kanban-column__head") as HTMLElement;

interface MountOptions {
    tasks?: KanbanTask[];
    sorts?: Record<string, SortChoice>;
    onSort?: (stageId: string, choice: SortChoice | null) => void;
    onToggleCollapsed?: (id: ColumnId) => void;
    collapsed?: ColumnId[];
    narrow?: boolean;
    act?: ReturnType<typeof vi.fn>;
}

function mount(over: MountOptions | (() => MountOptions) = {}) {
    const opts = typeof over === "function" ? over : () => over;
    const act = opts().act ?? vi.fn();
    return render(() => (
        <KanbanBoard
            tasks={opts().tasks ?? []}
            untracked={[]}
            agents={[]}
            model={{ act } as unknown as KanbanModel}
            now={NOW}
            holding={() => undefined}
            onOpen={() => {}}
            onOpenAgent={() => {}}
            reviewLimit={0}
            reviewTotal={0}
            collapsed={opts().collapsed}
            onToggleCollapsed={opts().onToggleCollapsed}
            sorts={opts().sorts}
            onSort={opts().onSort}
            narrow={opts().narrow}
        />
    ));
}

const SORT_NAMES = ["Manual order", "Date updated", "Date created", "Agent", "Task number", "State"];

beforeEach(() => {
    targets.length = 0;
});
afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
});

describe("the sort button in every section head", () => {
    it("sits in every wide head between the count and the collapse chevron", () => {
        mount({ onToggleCollapsed: vi.fn(), tasks: [task("r1", "review")] });
        for (const name of ["Needs you", "Backlog", "In Research", "Spec'd", "In progress", "Review", "Merged", "Released"]) {
            const h = head(name);
            const order = Array.from(
                h.querySelectorAll(".kanban-column__count, .kanban-column__sort-slot, .kanban-column__collapse")
            ).map((el) =>
                el.classList.contains("kanban-column__count")
                    ? "count"
                    : el.classList.contains("kanban-column__sort-slot")
                      ? "sort"
                      : "collapse"
            );
            expect(order, name).toEqual(["count", "sort", "collapse"]);
            expect(within(h).getByRole("button", { name: `Sort ${name}: manual order` })).toHaveClass("kanban-column__sort");
            expect(within(h).getByRole("button", { name: `Collapse ${name}` })).toHaveClass("kanban-column__collapse");
        }
    });

    it("sits after the count at the right edge in the narrow list, with no collapse control", () => {
        mount({ narrow: true, tasks: [task("r1", "review")] });
        const h = head("Review");
        expect(h.querySelector(".kanban-column__collapse")).toBeNull();
        const order = Array.from(h.querySelectorAll(".kanban-column__count, .kanban-column__sort-slot")).map((el) =>
            el.classList.contains("kanban-column__count") ? "count" : "sort"
        );
        expect(order).toEqual(["count", "sort"]);
        // A narrow-folded head keeps the button too.
        expect(within(head("Merged")).getByRole("button", { name: "Sort Merged: manual order" })).toBeTruthy();
    });

    it("has no button on a collapsed strip", () => {
        mount({
            tasks: [task("r1", "review")],
            collapsed: ["review"],
            onToggleCollapsed: vi.fn(),
        });
        expect(within(column("Review")).queryByRole("button", { name: /Sort Review/ })).toBeNull();
        expect(column("Review").querySelector(".kanban-collapsed")).not.toBeNull();
        expect(within(head("Backlog")).getByRole("button", { name: "Sort Backlog: manual order" })).toBeTruthy();
    });
});

describe("the sort menu", () => {
    it("lists Manual order and the five keys, checks the current one, and flips direction on a second pick", async () => {
        const [sorts, setSorts] = createSignal<Record<string, SortChoice>>({});
        const onSort = vi.fn((stageId: string, choice: SortChoice | null) => {
            setSorts(choice ? { [stageId]: choice } : {});
        });
        mount(() => ({ tasks: [task("r1", "review"), task("r2", "review", { updated_at: 2000 })], sorts: sorts(), onSort }));

        const open = async () => {
            const button = within(head("Review")).getByRole("button", { name: /^Sort Review:/ });
            fireEvent.click(button);
            return screen.findAllByRole("menuitemradio");
        };

        let rows = await open();
        expect(rows.map((r) => r.textContent)).toEqual(SORT_NAMES);
        expect(rows[0].getAttribute("aria-checked")).toBe("true");
        expect(rows[0]).toHaveTextContent("Manual order");
        fireEvent.click(rows[1]);
        expect(onSort).toHaveBeenLastCalledWith("review", { key: "updated", dir: "desc" });

        // The button now says the sort in words, and draws the down arrow.
        const sortedButton = within(head("Review")).getByRole("button", { name: "Sort Review: Date updated, newest first" });
        expect(sortedButton).toHaveClass("ui-tone-accent");
        expect(head("Review").querySelector(".kanban-column__sort-dir")).toHaveClass("fa-arrow-down");

        rows = await open();
        expect(rows[1].getAttribute("aria-checked")).toBe("true");
        expect(rows[1].querySelector(".kanban-sort__arrow")).toHaveClass("fa-arrow-down");
        fireEvent.click(rows[1]);
        expect(onSort).toHaveBeenLastCalledWith("review", { key: "updated", dir: "asc" });
        within(head("Review")).getByRole("button", { name: "Sort Review: Date updated, oldest first" });
        expect(head("Review").querySelector(".kanban-column__sort-dir")).toHaveClass("fa-arrow-up");

        // Another key starts at its own default direction.
        rows = await open();
        fireEvent.click(rows[3]);
        expect(onSort).toHaveBeenLastCalledWith("review", { key: "agent", dir: "asc" });
        within(head("Review")).getByRole("button", { name: "Sort Review: Agent, A to Z" });

        // Manual order clears the choice.
        rows = await open();
        fireEvent.click(rows[0]);
        expect(onSort).toHaveBeenLastCalledWith("review", null);
        within(head("Review")).getByRole("button", { name: "Sort Review: manual order" });
        expect(head("Review").querySelector(".kanban-column__sort-dir")).toBeNull();
    });

    it("draws the section's cards in the chosen order, and redraws them on the flip", () => {
        const [sorts, setSorts] = createSignal<Record<string, SortChoice>>({ review: { key: "number", dir: "desc" } });
        const tasks = [
            task("r1", "review", { card: { num: 1 } }),
            task("r2", "review", { card: { num: 2 } }),
            task("r3", "review", { card: { num: 3 } }),
        ];
        mount(() => ({ tasks, sorts: sorts(), onSort: (_stage, choice) => setSorts(choice ? { review: choice } : {}) }));
        const ids = () => Array.from(column("Review").querySelectorAll("[data-testid^=card-]")).map((el) => el.getAttribute("data-testid"));
        expect(ids()).toEqual(["card-r3", "card-r2", "card-r1"]);

        fireEvent.click(within(head("Review")).getByRole("button", { name: "Sort Review: Task number, highest first" }));
        return screen.findAllByRole("menuitemradio").then((rows) => {
            fireEvent.click(rows[4]);
            expect(ids()).toEqual(["card-r1", "card-r2", "card-r3"]);
        });
    });
});

describe("the narrow head", () => {
    it("opens the menu from the sort button without folding the section, and Enter or Space on it does not fold", async () => {
        const onSort = vi.fn();
        mount({ narrow: true, tasks: [task("r1", "review")], onSort });
        const h = head("Review");
        expect(h).toHaveAttribute("aria-expanded", "true");
        const button = within(h).getByRole("button", { name: "Sort Review: manual order" });
        fireEvent.keyDown(button, { key: "Enter" });
        fireEvent.keyDown(button, { key: " " });
        expect(column("Review")).not.toHaveClass("kanban-column--folded");
        expect(h).toHaveAttribute("aria-expanded", "true");

        fireEvent.click(button);
        const rows = await screen.findAllByRole("menuitemradio");
        expect(rows.map((r) => r.textContent)).toEqual(SORT_NAMES);
        expect(column("Review")).not.toHaveClass("kanban-column--folded");
        expect(h).toHaveAttribute("aria-expanded", "true");
        fireEvent.click(rows[1]);
        expect(onSort).toHaveBeenCalledWith("review", { key: "updated", dir: "desc" });
        expect(column("Review")).not.toHaveClass("kanban-column--folded");
    });
});

describe("dragging in a sorted waiting section", () => {
    it("still gives a task to an agent, writes today's end-of-group rank, and going back to Manual shows it last", async () => {
        const act = vi.fn();
        const b1 = task("b1", "open", { target_agent: "Bob", created_at: 1000, card: { num: 5 } });
        const b2 = task("b2", "open", { target_agent: "Bob", created_at: 2000, card: { num: 2 } });
        const [tasks, setTasks] = createSignal<KanbanTask[]>([b1, b2]);
        const [sorts, setSorts] = createSignal<Record<string, SortChoice>>({ backlog: { key: "number", dir: "asc" } });
        mount(() => ({
            tasks: tasks(),
            sorts: sorts(),
            act,
            onSort: (_stage, choice) => setSorts(choice ? { backlog: choice } : {}),
        }));
        const bobCards = () =>
            Array.from(column("Backlog").querySelectorAll(".kanban-group"))
                .filter((g) => g.textContent?.includes("Bob"))
                .flatMap((g) => Array.from(g.querySelectorAll("[data-testid^=card-]")).map((el) => el.getAttribute("data-testid")));
        expect(bobCards()).toEqual(["card-b2", "card-b1"]);

        const group = Array.from(column("Backlog").querySelectorAll(".kanban-group")).find((g) => g.textContent?.includes("Bob"))!;
        const target = targets.find((t) => t.element === group || group.contains(t.element))!;
        vi.useFakeTimers();
        target.onDrop(dragged("w9"));
        vi.runAllTimers();
        vi.useRealTimers();
        // The last task of Bob's manual order is b2 (rank 2000), so the rank is 2000 + 1000, as today.
        expect(act).toHaveBeenCalledWith({ action: "move", id: "w9", agent: "Bob", rank: 3000 });

        // The move lands w9 in Bob's group; while sorted by number it takes its sorted place.
        const w9 = task("w9", "open", { target_agent: "Bob", created_at: 5000, card: { num: 3 } });
        setTasks([b1, b2, w9]);
        expect(bobCards()).toEqual(["card-b2", "card-w9", "card-b1"]);

        // Back to Manual: the group's own order (rank) puts it last.
        await (async () => {
            fireEvent.click(within(head("Backlog")).getByRole("button", { name: "Sort Backlog: Task number, lowest first" }));
            const rows = await screen.findAllByRole("menuitemradio");
            fireEvent.click(rows[0]);
        })();
        expect(sorts()).toEqual({});
        expect(bobCards()).toEqual(["card-b1", "card-b2", "card-w9"]);
    });
});
