// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A refresh that changes one task updates the board in place: the column heads, the section bar's links and the
// cards of the tasks that did not change stay the same elements, and only what changed is written. A rebuilt list
// is main-thread time on every refresh (the Kanban refreshes every 15 s and on every queue event).

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("./kanban-card", () => ({
    AgentChip: () => null,
    KanbanCard: (p: { task: { id: string; title: string } }) => (
        <div class="kanban-card" data-task={p.task.id}>
            {p.task.title}
        </div>
    ),
    UntrackedCard: () => null,
    agentStateWords: () => "",
}));

import { KanbanBoard } from "./kanban-board";
import type { KanbanModel } from "./kanban-model";
import type { KanbanTask } from "./kanban-types";

function task(num: number, state: KanbanTask["state"], updated_at: number): KanbanTask {
    return {
        id: `w${num}`,
        title: `task ${num}`,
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
        created_at: updated_at,
        updated_at,
        result: "",
        holder: null,
        card: {
            num,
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
            updated_at,
        },
    } as KanbanTask;
}

const NOW = 10_000_000;
const first = [task(1, "review", NOW - 7_200_000), task(2, "review", NOW - 60_000), task(3, "held", NOW - 120_000)];

afterEach(cleanup);

function mount(start: KanbanTask[] = first) {
    const [tasks, setTasks] = createSignal<KanbanTask[]>(start);
    const view = render(() => (
        <KanbanBoard
            tasks={tasks()}
            untracked={[]}
            agents={[]}
            model={{ act: vi.fn() } as unknown as KanbanModel}
            now={NOW}
            holding={() => undefined}
            onOpen={() => {}}
            onOpenAgent={() => {}}
            reviewLimit={0}
            reviewTotal={2}
            narrow
            sectionBar
        />
    ));
    const nodes = (selector: string) => [...view.container.querySelectorAll(selector)];
    return { setTasks, nodes };
}

describe("a refresh of the Kanban board", () => {
    it("keeps the column heads, the section links and the unchanged cards, and writes the new count", () => {
        const { setTasks, nodes } = mount();
        const heads = nodes(".kanban-column__head");
        const links = nodes(".kanban-section-bar__link");
        const cards = nodes(".kanban-card");
        expect(heads.length).toBeGreaterThan(0);
        expect(links.length).toBe(heads.length);
        expect(cards.length).toBe(3);

        // A new array holding the same task objects, and one task more.
        setTasks([...first, task(4, "review", NOW - 1_000)]);

        expect(nodes(".kanban-column__head")).toEqual(heads);
        nodes(".kanban-column__head").forEach((h, i) => expect(h).toBe(heads[i]));
        nodes(".kanban-section-bar__link").forEach((l, i) => expect(l).toBe(links[i]));
        const after = nodes(".kanban-card");
        expect(after.length).toBe(4);
        for (const c of cards) expect(after).toContain(c);
        // The count is what changed, and it is written into the same element.
        const review = heads.find((h) => h.textContent?.includes("Review"));
        expect(review?.querySelector(".kanban-column__count")?.textContent).toContain("3");
    });

    it("keeps everything when a refresh brings the same tasks in a new array", () => {
        const { setTasks, nodes } = mount();
        const heads = nodes(".kanban-column__head");
        const links = nodes(".kanban-section-bar__link");
        const cards = nodes(".kanban-card");
        setTasks([...first]);
        nodes(".kanban-column__head").forEach((h, i) => expect(h).toBe(heads[i]));
        nodes(".kanban-section-bar__link").forEach((l, i) => expect(l).toBe(links[i]));
        nodes(".kanban-card").forEach((c, i) => expect(c).toBe(cards[i]));
    });

    it("writes a changed task into the card it has, and leaves the other cards alone", () => {
        const { setTasks, nodes } = mount();
        const cards = nodes(".kanban-card");
        const changed = { ...first[1], title: "renamed", updated_at: NOW - 500 } as KanbanTask;
        setTasks([first[0], changed, first[2]]);
        const after = nodes(".kanban-card");
        expect(after.length).toBe(3);
        for (const c of cards) expect(after).toContain(c);
        expect(nodes('.kanban-card[data-task="w2"]')[0].textContent).toBe("renamed");
        expect(nodes('.kanban-card[data-task="w2"]')[0]).toBe(cards.find((c) => c.getAttribute("data-task") === "w2"));
    });

    it("does the same in a column long enough to be windowed", () => {
        const many = Array.from({ length: 80 }, (_, i) => task(i + 1, "review", NOW - (i + 1) * 1000));
        const { setTasks, nodes } = mount(many);
        const cards = nodes(".kanban-window__item");
        expect(cards.length).toBeGreaterThan(0);
        const heads = nodes(".kanban-column__head");
        setTasks(many.map((t, i) => (i === 3 ? ({ ...t, title: "renamed", updated_at: NOW - 100 } as KanbanTask) : t)));
        const after = nodes(".kanban-window__item");
        for (const c of cards) expect(after).toContain(c);
        nodes(".kanban-column__head").forEach((h, i) => expect(h).toBe(heads[i]));
    });
});
