// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, test } from "vitest";

import { defaultStages, type KanbanStage } from "./kanban-stages";
import type { KanbanTaskStep } from "./kanban-types";
import { duration, endedAt, segmentsOf, stepColours, within } from "./task-steps";
import { TaskTime } from "./task-timeline";

const MIN = 60_000;

function step(at: number, name: string, more: Partial<KanbanTaskStep> = {}): KanbanTaskStep {
    return { at: at * MIN, step: name, waiting: false, ended: false, who: "", rebuilt: false, ...more };
}

const stages = defaultStages();
const worked = [
    step(0, "backlog"),
    step(10, "progress", { who: "Pip" }),
    step(30, "needs", { who: "Pip", waiting: true }),
    step(45, "progress", { who: "Pip" }),
];

const shape = (steps: KanbanTaskStep[], now: number) =>
    segmentsOf(steps, stages, now * MIN).map((s) => [s.stage.id, s.from / MIN, s.to / MIN, s.waiting]);

describe("a task's parts", () => {
    test("each row lasts until the next, and the last until now", () => {
        expect(shape(worked, 60)).toEqual([
            ["backlog", 0, 10, false],
            ["progress", 10, 30, false],
            ["needs", 30, 45, true],
            ["progress", 45, 60, false],
        ]);
    });

    test("the row that ended the task draws nothing after it", () => {
        const done = [...worked, step(50, "merged", { ended: true })];
        expect(shape(done, 90).at(-1)).toEqual(["progress", 45, 50, false]);
        expect(endedAt(done)).toBe(50 * MIN);
        expect(endedAt(worked)).toBeNull();
        // Released a day later: it still ended when it was finished.
        expect(endedAt([...done, step(1500, "released", { ended: true })])).toBe(50 * MIN);
    });

    test("parts that touch and say the same are one", () => {
        const boards: KanbanStage[] = [{ id: "all", name: "Doing", colour: "active", takes: ["backlog", "progress"] }];
        const parts = segmentsOf([step(0, "backlog"), step(5, "progress")], boards, 9 * MIN);
        expect(parts.map((s) => [s.from, s.to])).toEqual([[0, 9 * MIN]]);
    });

    test("a window cuts the parts to what falls inside it", () => {
        const cut = within(segmentsOf(worked, stages, 60 * MIN), 20 * MIN, 40 * MIN);
        expect(cut.map((s) => [s.stage.id, s.from / MIN, s.to / MIN])).toEqual([
            ["progress", 20, 30],
            ["needs", 30, 40],
        ]);
    });
});

describe("a step's colour", () => {
    const board = (names: [string, KanbanStage["colour"]][]): KanbanStage[] =>
        names.map(([name, colour]) => ({ id: name, name, colour, takes: ["progress"] }));

    test("two steps of different factories never share one while there are colours left", () => {
        const colours = stepColours([board([["Research", "research"], ["Building", "active"]]), board([["Triage", "research"], ["Answering", "active"]])]);
        expect(colours.get("Research")).toBe("research");
        expect(colours.get("Building")).toBe("active");
        expect(new Set(colours.values()).size).toBe(4);
    });

    test("eleven step names have eleven colours", () => {
        const names = [..."abcdefghijk"].map((n): [string, KanbanStage["colour"]] => [n, "active"]);
        expect(new Set(stepColours([board(names)]).values()).size).toBe(11);
    });

    test("a step where work happens chooses before a step where a task only queues", () => {
        const queue: KanbanStage = { id: "q", name: "Inbox", colour: "active", takes: ["backlog"] };
        const colours = stepColours([[queue, ...board([["Building", "active"]])]]);
        expect(colours.get("Building")).toBe("active");
        expect(colours.get("Inbox")).not.toBe("active");
    });

    test("steps that show have their own colour before steps that no task has been in", () => {
        const unseen = [..."abcdefghijk"].map((n): [string, KanbanStage["colour"]] => [n, "active"]);
        const queue = (name: string): KanbanStage => ({ id: name, name, colour: "research", takes: ["backlog"] });
        const colours = stepColours([[...board(unseen), queue("Backlog"), queue("Questions")]], new Set(["Backlog", "Questions"]));
        expect(colours.get("Backlog")).not.toBe(colours.get("Questions"));
    });

    test("a grey step that only queues is grey among several factories too", () => {
        const queue = (name: string): KanbanStage => ({ id: name, name, colour: "muted", takes: ["backlog"] });
        expect(stepColours([[queue("Inbox")], [queue("Backlog")]]).get("Backlog")).toBe("muted");
    });

    test("the colour of waiting is never handed out", () => {
        const names = ["a", "b", "c", "d", "e", "f", "g", "h", "i"].map((n): [string, KanbanStage["colour"]] => [n, "research"]);
        expect([...stepColours([board(names)]).values()]).not.toContain("attention");
    });
});

test("a length of time reads in its two largest units", () => {
    expect([duration(12 * MIN), duration(125 * MIN), duration(120 * MIN), duration(28 * 60 * MIN)]).toEqual(["12m", "2h 5m", "2h", "1d 4h"]);
});

describe("a task's time in its details", () => {
    afterEach(cleanup);

    test("writes each part out and says what isn't recorded", () => {
        render(() => <TaskTime steps={worked} stages={stages} now={60 * MIN} />);
        expect(screen.getAllByRole("listitem").map((li) => li.textContent)).toHaveLength(4);
        expect(screen.getByText(/isn't recorded/)).toBeTruthy();
        expect(screen.queryByText(/rebuilt/)).toBeNull();
    });

    test("says when the earlier part was rebuilt", () => {
        render(() => <TaskTime steps={[step(0, "backlog", { rebuilt: true })]} stages={stages} now={MIN} />);
        expect(screen.getByText(/rebuilt/)).toBeTruthy();
    });
});
