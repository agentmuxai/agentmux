// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Sorting a Kanban section (SPEC_KANBAN_SECTION_SORT_2026_12_20.md §4): every key in both directions,
// ties by number then id, stability, Manual order unchanged, the waiting section's groups under Agent,
// and the `kanban:sort` meta's damaged and other-board entries.

import { describe, expect, it } from "vitest";

import { backlogGroups, type BacklogGroup } from "./kanban-columns";
import {
    compareTasks,
    DEFAULT_SORT_DIR,
    flipSortDir,
    formatSort,
    parseSort,
    parseSortChoice,
    sameSortStore,
    sortDirectionWord,
    sortKeyLabel,
    sortTip,
    withSort,
    type SortChoice,
    type SortKey,
} from "./kanban-sort";
import { defaultStages, stageTasks, type KanbanStage } from "./kanban-stages";
import type { KanbanAgent, KanbanTask } from "./kanban-types";

function task(over: Omit<Partial<KanbanTask>, "card"> & { card?: Partial<KanbanTask["card"]> } = {}): KanbanTask {
    const { card, ...rest } = over;
    return {
        id: "t",
        title: "t",
        payload: "",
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
        created_at: 0,
        updated_at: 0,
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
            updated_at: 0,
            after: [],
            ...card,
        },
        ...rest,
    } as unknown as KanbanTask;
}

/** One stage showing every source, so all eight states can be sorted together. */
const ALL: KanbanStage = {
    id: "all",
    name: "All",
    colour: "muted",
    takes: ["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"],
};

// Ties: updated t2 and t5 both 300; created t1 and t6 both 400; no number t3; no agent t3 and t7;
// a holder (t8, Carol) that differs from the display case of its target.
const ALL_TASKS: KanbanTask[] = [
    task({ id: "t1", state: "open", created_at: 400, updated_at: 100, target_agent: "mika", target_agent_name: "Mika", card: { num: 5 } }),
    task({
        id: "t2",
        state: "blocked",
        created_at: 300,
        updated_at: 300,
        target_agent: "amy",
        target_agent_name: "Amy",
        claimed_by: "amy",
        claimed_by_name: "Amy",
        card: { num: 2 },
    }),
    task({ id: "t3", state: "failed", created_at: 200, updated_at: 200, card: { num: undefined } }),
    task({ id: "t4", state: "held", created_at: 100, updated_at: 400, target_agent: "zed", target_agent_name: "Zed", card: { num: 8 } }),
    task({
        id: "t5",
        state: "claimed",
        created_at: 600,
        updated_at: 300,
        target_agent: "bob",
        target_agent_name: "Bob",
        claimed_by: "bob",
        claimed_by_name: "Bob",
        card: { num: 1 },
    }),
    task({ id: "t6", state: "review", created_at: 400, updated_at: 500, target_agent: "mika", target_agent_name: "Mika", card: { num: 6 } }),
    task({ id: "t7", state: "done", created_at: 700, updated_at: 600, card: { num: 3 } }),
    task({
        id: "t8",
        state: "cancelled",
        created_at: 800,
        updated_at: 700,
        target_agent: "carol",
        target_agent_name: "carol",
        claimed_by: "Carol",
        claimed_by_name: "Carol",
        card: { num: 7 },
    }),
];

const ORDER: Record<string, string[]> = {
    "updated:asc": ["t1", "t3", "t5", "t2", "t4", "t6", "t7", "t8"],
    "updated:desc": ["t8", "t7", "t6", "t4", "t5", "t2", "t3", "t1"],
    "created:asc": ["t4", "t3", "t2", "t1", "t6", "t5", "t7", "t8"],
    "created:desc": ["t8", "t7", "t5", "t1", "t6", "t2", "t3", "t4"],
    "agent:asc": ["t2", "t5", "t8", "t1", "t6", "t4", "t7", "t3"],
    "agent:desc": ["t4", "t1", "t6", "t8", "t5", "t2", "t7", "t3"],
    "number:asc": ["t5", "t2", "t7", "t1", "t6", "t8", "t4", "t3"],
    "number:desc": ["t4", "t8", "t6", "t1", "t7", "t2", "t5", "t3"],
    "state:asc": ["t3", "t2", "t4", "t1", "t5", "t6", "t7", "t8"],
    "state:desc": ["t8", "t7", "t6", "t5", "t1", "t4", "t2", "t3"],
};

describe("each sort key in both directions", () => {
    const keys: SortKey[] = ["updated", "created", "agent", "number", "state"];
    for (const key of keys) {
        for (const dir of ["asc", "desc"] as const) {
            it(`${key} ${dir}`, () => {
                const sort: SortChoice = { key, dir };
                const result = stageTasks(ALL_TASKS, ALL, sort).map((t) => t.id);
                expect(result).toEqual(ORDER[`${key}:${dir}`]);
            });
        }
    }

    it("has the default direction the menu starts each key at", () => {
        expect(DEFAULT_SORT_DIR).toEqual({ updated: "desc", created: "desc", agent: "asc", number: "asc", state: "asc" });
        expect(flipSortDir("asc")).toBe("desc");
        expect(flipSortDir("desc")).toBe("asc");
    });
});

describe("ties and stability", () => {
    it("breaks ties by task number lowest first, in both directions, then by id", () => {
        const a = task({ id: "a", updated_at: 50, card: { num: 9 } });
        const b = task({ id: "b", updated_at: 50, card: { num: 4 } });
        expect([a, b].sort((x, y) => compareTasks(x, y, { key: "updated", dir: "asc" })).map((t) => t.id)).toEqual(["b", "a"]);
        expect([a, b].sort((x, y) => compareTasks(x, y, { key: "updated", dir: "desc" })).map((t) => t.id)).toEqual(["b", "a"]);
        const c = task({ id: "c", updated_at: 50, card: { num: 4 } });
        expect([c, b].sort((x, y) => compareTasks(x, y, { key: "updated", dir: "desc" })).map((t) => t.id)).toEqual(["b", "c"]);
    });

    it("gives the same order on two calls and leaves the input alone", () => {
        const input = [...ALL_TASKS];
        const before = input.map((t) => t.id);
        const sort: SortChoice = { key: "created", dir: "desc" };
        const first = stageTasks(input, ALL, sort).map((t) => t.id);
        const second = stageTasks(input, ALL, sort).map((t) => t.id);
        expect(second).toEqual(first);
        expect(input.map((t) => t.id)).toEqual(before);
    });

    it("puts tasks without a number last in both directions", () => {
        const noNum = task({ id: "x", updated_at: 900, card: { num: undefined } });
        const one = task({ id: "y", updated_at: 1, card: { num: 1 } });
        const asc = [noNum, one].sort((a, b) => compareTasks(a, b, { key: "number", dir: "asc" })).map((t) => t.id);
        const desc = [noNum, one].sort((a, b) => compareTasks(a, b, { key: "number", dir: "desc" })).map((t) => t.id);
        expect(asc).toEqual(["y", "x"]);
        expect(desc).toEqual(["y", "x"]);
    });
});

describe("Manual order today", () => {
    const waiting: KanbanTask[] = [
        task({ id: "w1", state: "open", created_at: 900, updated_at: 900, priority: 0, target_agent: "mika", target_agent_name: "Mika", card: { num: 11 } }),
        task({ id: "w2", state: "open", created_at: 100, updated_at: 100, priority: 5, target_agent: "mika", target_agent_name: "Mika", card: { num: 10 } }),
        task({ id: "w3", state: "held", created_at: 300, updated_at: 300, priority: 0, target_agent: "zed", target_agent_name: "Zed", card: { num: 12 } }),
        task({ id: "w4", state: "open", created_at: 350, updated_at: 350, priority: 0, card: { num: 13 } }),
    ];
    const review: KanbanTask[] = [
        task({ id: "r1", state: "review", updated_at: 1, card: { num: 1 } }),
        task({ id: "r2", state: "review", updated_at: 2, card: { num: 2 } }),
    ];
    const agents: KanbanAgent[] = [];

    it("keeps the waiting stage's stageTasks order exactly (priority, then rank)", () => {
        const backlog = defaultStages()[0];
        expect(stageTasks(waiting, backlog).map((t) => t.id)).toEqual(["w2", "w3", "w4", "w1"]);
        expect(stageTasks(waiting, backlog, null).map((t) => t.id)).toEqual(["w2", "w3", "w4", "w1"]);
    });

    it("keeps backlogGroups' groups and task order exactly", () => {
        const shape = (groups: BacklogGroup[]) => groups.map((g) => ({ key: g.key, tasks: g.tasks.map((t) => t.id) }));
        expect(shape(backlogGroups(waiting, agents, "backlog"))).toEqual([
            { key: "mika", tasks: ["w2", "w1"] },
            { key: "zed", tasks: ["w3"] },
            { key: "", tasks: ["w4"] },
        ]);
        expect(shape(backlogGroups(waiting, agents, "backlog", null))).toEqual(
            shape(backlogGroups(waiting, agents, "backlog"))
        );
    });

    it("keeps a non-waiting stage newest-change-first", () => {
        const reviewStage = defaultStages()[5];
        expect(stageTasks(review, reviewStage).map((t) => t.id)).toEqual(["r2", "r1"]);
        expect(stageTasks(review, reviewStage, null).map((t) => t.id)).toEqual(["r2", "r1"]);
    });
});

describe("a waiting stage with Agent or another key", () => {
    const agents: KanbanAgent[] = [];
    const waiting: KanbanTask[] = [
        task({ id: "u1", state: "open", created_at: 50, target_agent: "", card: { num: 9 } }),
        task({ id: "z1", state: "open", created_at: 20, target_agent: "zed", target_agent_name: "Zed", card: { num: 6 } }),
        task({ id: "w1", state: "open", created_at: 900, target_agent: "mika", target_agent_name: "Mika", card: { num: 11 } }),
        task({ id: "a1", state: "open", created_at: 30, target_agent: "amy", target_agent_name: "Amy", card: { num: 4 } }),
        task({ id: "w2", state: "open", created_at: 100, target_agent: "mika", target_agent_name: "Mika", card: { num: 10 } }),
    ];
    const shape = (groups: BacklogGroup[]) => groups.map((g) => ({ key: g.key, tasks: g.tasks.map((t) => t.id) }));

    it("orders the groups A to Z, then Z to A, anyone last in both, and the group itself by number", () => {
        const asc = shape(backlogGroups(waiting, agents, "backlog", { key: "agent", dir: "asc" }));
        expect(asc).toEqual([
            { key: "amy", tasks: ["a1"] },
            { key: "mika", tasks: ["w2", "w1"] },
            { key: "zed", tasks: ["z1"] },
            { key: "", tasks: ["u1"] },
        ]);
        const desc = shape(backlogGroups(waiting, agents, "backlog", { key: "agent", dir: "desc" }));
        expect(desc).toEqual([
            { key: "zed", tasks: ["z1"] },
            { key: "mika", tasks: ["w2", "w1"] },
            { key: "amy", tasks: ["a1"] },
            { key: "", tasks: ["u1"] },
        ]);
    });

    it("orders the groups by the agent's display name when it differs from its internal name", () => {
        const withDisplay: KanbanAgent[] = [
            { name: "alpha", display: "Zoe", uid: "u-alpha", block_id: "b-alpha", state: "idle" },
            { name: "beta", display: "Alice", uid: "u-beta", block_id: "b-beta", state: "idle" },
            { name: "gamma", display: null, uid: "u-gamma", block_id: "b-gamma", state: "idle" },
        ];
        const waitingWithDisplay = [
            task({ id: "a1", state: "open", target_agent: "alpha", target_agent_uid: "u-alpha", card: { num: 1 } }),
            task({ id: "b1", state: "open", target_agent: "beta", target_agent_uid: "u-beta", card: { num: 2 } }),
            task({ id: "g1", state: "open", target_agent: "gamma", target_agent_uid: "u-gamma", card: { num: 3 } }),
            task({ id: "u1", state: "open", target_agent: "", card: { num: 4 } }),
        ];
        const asc = backlogGroups(waitingWithDisplay, withDisplay, "backlog", { key: "agent", dir: "asc" });
        expect(asc.map((g) => g.key)).toEqual(["beta", "gamma", "alpha", ""]);
        const desc = backlogGroups(waitingWithDisplay, withDisplay, "backlog", { key: "agent", dir: "desc" });
        expect(desc.map((g) => g.key)).toEqual(["alpha", "gamma", "beta", ""]);
    });

    it("keeps the groups in alphabetical order with anyone last under every other key, sorting inside them", () => {
        const shape2 = shape(backlogGroups(waiting, agents, "backlog", { key: "number", dir: "desc" }));
        expect(shape2).toEqual([
            { key: "amy", tasks: ["a1"] },
            { key: "mika", tasks: ["w1", "w2"] },
            { key: "zed", tasks: ["z1"] },
            { key: "", tasks: ["u1"] },
        ]);
    });
});

describe("kanban:sort meta", () => {
    it("parses valid entries and ignores damaged ones without throwing", () => {
        const damaged = {
            main: {
                review: "updated:desc",
                number: "number:asc",
                unknownKey: "priority:asc",
                badDir: "agent:sideways",
                noDir: "agent",
                tooMany: "agent:asc:extra",
                numberValue: 5,
                object: { key: "agent", dir: "asc" },
                nullValue: null,
            },
            work: { backlog: "state:asc" },
        };
        expect(parseSort(damaged, "main")).toEqual({
            review: { key: "updated", dir: "desc" },
            number: { key: "number", dir: "asc" },
        });
        expect(parseSort(damaged, "work")).toEqual({ backlog: { key: "state", dir: "asc" } });
        for (const bad of [null, undefined, "x", 4, ["a"], { main: "x" }, { main: [] }, { main: null }]) {
            expect(parseSort(bad, "main")).toEqual({});
        }
    });

    it("formats and parses a choice, and rejects unknown shapes", () => {
        const choice: SortChoice = { key: "state", dir: "desc" };
        expect(formatSort(choice)).toBe("state:desc");
        expect(parseSortChoice("state:desc")).toEqual(choice);
        expect(parseSortChoice("state")).toBeNull();
        expect(parseSortChoice("bogus:asc")).toBeNull();
        expect(parseSortChoice(1)).toBeNull();
    });

    it("writes one stage's choice and keeps every other board and stage entry", () => {
        const raw = { main: { review: "updated:desc", other: "agent:asc" }, work: { review: "state:asc" }, broken: 7 };
        expect(withSort(raw, "main", "review", null)).toEqual({
            main: { other: "agent:asc" },
            work: { review: "state:asc" },
            broken: 7,
        });
        expect(withSort({}, "main", "review", { key: "number", dir: "desc" })).toEqual({ main: { review: "number:desc" } });
        expect(withSort({ main: { review: "number:desc" } }, "work", "backlog", { key: "agent", dir: "asc" })).toEqual({
            main: { review: "number:desc" },
            work: { backlog: "agent:asc" },
        });
    });

    it("removes a board's entry when its last sort goes back to Manual", () => {
        const raw = { main: { review: "updated:desc" }, work: { backlog: "agent:asc" } };
        expect(withSort(raw, "main", "review", { key: "updated", dir: "desc" })).toEqual(raw);
        expect(withSort(raw, "main", "review", null)).toEqual({ work: { backlog: "agent:asc" } });
    });

    it("compares two stores regardless of key order", () => {
        expect(sameSortStore({ main: { a: "agent:asc", b: "state:desc" } }, { main: { b: "state:desc", a: "agent:asc" } })).toBe(true);
        expect(sameSortStore({ main: { a: "agent:asc" } }, { main: { a: "agent:desc" } })).toBe(false);
        expect(sameSortStore(undefined, {})).toBe(false);
        expect(sameSortStore(undefined, undefined)).toBe(true);
    });

    it("reads another board's sorts separately", () => {
        const raw = withSort({}, "main", "review", { key: "updated", dir: "desc" });
        const withWork = withSort(raw, "work", "review", { key: "number", dir: "asc" });
        expect(parseSort(withWork, "main")).toEqual({ review: { key: "updated", dir: "desc" } });
        expect(parseSort(withWork, "work")).toEqual({ review: { key: "number", dir: "asc" } });
    });
});

describe("the words the button and menu show", () => {
    it("names each key and direction in words", () => {
        expect(sortKeyLabel("updated")).toBe("Date updated");
        expect(sortKeyLabel("created")).toBe("Date created");
        expect(sortKeyLabel("agent")).toBe("Agent");
        expect(sortKeyLabel("number")).toBe("Task number");
        expect(sortKeyLabel("state")).toBe("State");
        expect(sortDirectionWord({ key: "updated", dir: "desc" })).toBe("newest first");
        expect(sortDirectionWord({ key: "updated", dir: "asc" })).toBe("oldest first");
        expect(sortDirectionWord({ key: "created", dir: "desc" })).toBe("newest first");
        expect(sortDirectionWord({ key: "agent", dir: "asc" })).toBe("A to Z");
        expect(sortDirectionWord({ key: "agent", dir: "desc" })).toBe("Z to A");
        expect(sortDirectionWord({ key: "number", dir: "asc" })).toBe("lowest first");
        expect(sortDirectionWord({ key: "number", dir: "desc" })).toBe("highest first");
        expect(sortDirectionWord({ key: "state", dir: "asc" })).toBe("most in need first");
        expect(sortDirectionWord({ key: "state", dir: "desc" })).toBe("least in need first");
    });

    it("names the current sort in the tooltip and accessible name", () => {
        expect(sortTip("Review", null)).toBe("Sort Review: manual order");
        expect(sortTip("Review", { key: "updated", dir: "desc" })).toBe("Sort Review: Date updated, newest first");
        expect(sortTip("Review", { key: "number", dir: "asc" })).toBe("Sort Review: Task number, lowest first");
    });
});
