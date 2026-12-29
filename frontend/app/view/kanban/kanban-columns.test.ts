// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { formatResetTime } from "@/app/store/agent-unavailable";
import {
    backlogGroups,
    checklistProgress,
    columnOf,
    releaseOf,
    columnStats,
    columnTasks,
    isSpecd,
    matchesQuery,
    matchesWaits,
    needsCountOf,
    needsReason,
    stayReason,
    quotaReason,
    parseAfter,
    parseCollapsed,
    prLabel,
    rankBetween,
    repoLabel,
    repoLanes,
    requestedBy,
    headingSizeOf,
    reviewLimitOf,
    reviewLoad,
    stageWord,
    takesDrops,
    toggleCollapsed,
    untrackedAgents,
    waitingOn,
} from "./kanban-columns";
import type { KanbanAgent, KanbanAgentState, KanbanCardPr, KanbanTask, TaskState } from "./kanban-types";
import repositoryNames from "./repository-names.json";

function agent(name: string, state: KanbanAgentState, uid = `uid-${name}`): KanbanAgent {
    return { name, uid, block_id: `b-${name}`, state };
}

function task(num: number, state: TaskState, over: Partial<KanbanTask> = {}): KanbanTask {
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
        created_at: num * 1000,
        updated_at: num * 1000,
        result: "",
        holder: null,
        ...over,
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
            updated_at: 0,
            ...(over.card ?? {}),
        },
    };
}

describe("which column a task is in", () => {
    it("puts waiting tasks in the Backlog, handed-in ones in Review, finished ones in Merged", () => {
        expect(columnOf(task(1, "open"))).toBe("backlog");
        expect(columnOf(task(2, "held"))).toBe("backlog");
        expect(columnOf(task(3, "review"))).toBe("review");
        expect(columnOf(task(4, "done"))).toBe("merged");
        expect(columnOf(task(5, "cancelled"))).toBe("merged");
    });

    it("puts a spec or research task being worked In Research, any other In progress", () => {
        const working = { holder: agent("Naki-2", "working") };
        expect(columnOf(task(1, "claimed", { ...working, kind: "spec" }))).toBe("research");
        expect(columnOf(task(2, "claimed", { ...working, kind: "Research" }))).toBe("research");
        expect(columnOf(task(3, "claimed", { ...working, kind: "build" }))).toBe("progress");
        expect(columnOf(task(4, "claimed", working))).toBe("progress");
        // Needs you overrides the stage.
        expect(columnOf(task(5, "claimed", { kind: "spec", holder: agent("Naki-2", "error") }))).toBe("needs");
    });

    it("puts a waiting task whose spec was accepted in Spec'd, and only then", () => {
        const after = (state: TaskState, kind = "spec") => ({ id: "s", num: 9, title: "Spec: x", state, kind });
        const build = (...a: ReturnType<typeof after>[]) => task(1, "open", { kind: "build", card: { after: a } as KanbanTask["card"] });
        for (const s of ["open", "claimed", "blocked", "review", "failed"] as TaskState[]) {
            expect(columnOf(build(after(s)))).toBe("backlog");
        }
        expect(columnOf(build(after("done")))).toBe("specd");
        expect(isSpecd(build(after("done", "Spec")))).toBe(true);
        expect(columnOf(build(after("cancelled"))), "a cancelled spec approved nothing").toBe("backlog");
        expect(columnOf(build(after("done", "build"))), "a plain predecessor").toBe("backlog");
        expect(columnOf(build(after("done"), { ...after("open", ""), id: "p" })), "still waiting on another").toBe(
            "backlog"
        );
        expect(columnOf(build(after("done"), { ...after("done", ""), id: "p" }))).toBe("specd");
        const held = build(after("done"));
        held.state = "held";
        expect(columnOf(held), "held, and still approved").toBe("specd");
        // An older srv sends no kind: Backlog, as before.
        expect(columnOf(build({ id: "s", num: 9, title: "x", state: "done" } as ReturnType<typeof after>))).toBe("backlog");
    });

    it("puts a held task with a PR in Review, then Merged when it merges, then Released", () => {
        const working = { holder: agent("Naki-2", "working") };
        const pr = (over: Partial<KanbanTask["card"]>) => ({ card: { pr_url: "https://github.com/o/r/pull/1", ...over } as KanbanTask["card"] });
        expect(columnOf(task(1, "claimed", { ...working, ...pr({}) }))).toBe("review");
        expect(columnOf(task(2, "claimed", { ...working, ...pr({ pr: { merged_at: 5 } }) }))).toBe("merged");
        expect(columnOf(task(3, "done", pr({ pr: { merged_at: 5 } })))).toBe("merged");
        expect(columnOf(task(4, "done", pr({ pr: { merged_at: 5, released_in: "v0.59.41" } })))).toBe("released");
        expect(stageWord(task(5, "review", { kind: "Spec" }))).toBe("spec");
        expect(stageWord(task(6, "review"))).toBe("build");
    });

    it("does not take a merged pull request of another repository for the task's merge", () => {
        const working = { holder: agent("Naki-2", "working") };
        const linked = (pr_url: string, merged_at?: number) =>
            task(1, "claimed", { ...working, card: { repo: "Acme/App", pr_url, pr: merged_at ? { merged_at } : undefined } as KanbanTask["card"] });
        expect(columnOf(linked("https://github.com/acme/engine/pull/7"))).toBe("review");
        expect(columnOf(linked("https://github.com/acme/engine/pull/7", 5))).toBe("progress");
        expect(columnOf(linked("acme/engine#7", 5))).toBe("progress");
        expect(columnOf(linked("https://github.com/acme/app/pull/8", 5))).toBe("merged");
        expect(columnOf(linked("8", 5))).toBe("merged");
    });

    it("does not show another repository's release as the task's own until the task is finished", () => {
        const card = { repo: "acme/app", pr_url: "acme/engine#7", pr: { merged_at: 5, released_in: "v1" } } as KanbanTask["card"];
        for (const state of ["open", "held", "claimed", "blocked", "review"] as const) {
            expect(releaseOf(task(1, state, { card })), state).toBe("");
        }
        expect(releaseOf(task(2, "done", { card }))).toBe("v1");
        expect(releaseOf(task(3, "claimed", { card: { ...card, pr_url: "acme/app#8" } }))).toBe("v1");
    });

    it("reads a github.com address as the card's repository, and host/group/project as none", () => {
        const working = { holder: agent("Naki-2", "working") };
        const other = "https://github.com/acme/engine/pull/7";
        const own = "https://github.com/acme/app/pull/8";
        const column = (repo: string, pr_url: string) =>
            columnOf(task(1, "claimed", { ...working, card: { repo, pr_url, pr: { merged_at: 5 } } as KanbanTask["card"] }));
        for (const repo of ["https://github.com/Acme/App", "github.com/acme/app", "https://www.github.com/acme/app.git"]) {
            expect(column(repo, other), repo).toBe("progress");
            expect(column(repo, own), `${repo} own`).toBe("merged");
            expect(stayReason(inReview(repo, [pull("acme/app", "person")])), repo).toBeNull();
        }
        for (const repo of ["host/group/project", "https://gitlab.com/group/project", "gitlab.com/group/project"]) {
            expect(column(repo, other), repo).toBe("merged");
        }
    });

    it("takes any pull request as its own for a card whose repository is not a GitHub one", () => {
        const working = { holder: agent("Naki-2", "working") };
        const pr_url = "https://github.com/acme/app/pull/8";
        for (const repo of ["local:/home/x/proj", "local:C:/w/x", "gitlab.example.com/group/project", ""]) {
            const t = task(1, "claimed", { ...working, card: { repo, pr_url, pr: { merged_at: 5 } } as KanbanTask["card"] });
            expect(columnOf(t), repo).toBe("merged");
        }
    });

    it("judges a card repository by the shared name table", () => {
        const working = { holder: agent("Naki-2", "working") };
        const pr_url = "https://github.com/acme/engine/pull/7";
        for (const row of repositoryNames) {
            const t = task(1, "claimed", {
                ...working,
                card: { repo: row.repo, pr_url, pr: { merged_at: 5 } } as KanbanTask["card"],
            });
            expect(columnOf(t), row.repo).toBe(row.github ? "progress" : "merged");
        }
    });

    it("keeps a claimed task In progress while its holder works or idles", () => {
        expect(columnOf(task(1, "claimed", { holder: agent("Loap-3", "working") }))).toBe("progress");
        expect(columnOf(task(2, "claimed", { holder: agent("Loap-3", "idle") }))).toBe("progress");
    });

    it("moves it to Needs you when its holder asks, waits on a question, errors or is gone, and says why", () => {
        const asked = task(1, "blocked", { card: { question: "which branch?" } as KanbanTask["card"] });
        expect([columnOf(asked), needsReason(asked)]).toEqual(["needs", "asks: which branch?"]);
        const waiting = task(2, "claimed", { holder: agent("Loap-3", "waiting") });
        expect([columnOf(waiting), needsReason(waiting)]).toEqual(["needs", "waiting on you"]);
        expect(needsReason(task(3, "claimed", { holder: agent("Loap-3", "error") }))).toBe("agent errored");
        expect(needsReason(task(4, "claimed", { holder: null }))).toBe("agent closed");
        expect(needsReason(task(5, "failed", { attempts: 3 }))).toBe("failed after 3 attempts");
        expect(columnOf(task(5, "failed"))).toBe("needs");
    });
});

describe("a holder that can't work (SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §4.3)", () => {
    const RESETS = new Date(2026, 9, 25, 19, 0).getTime();
    const NOW = new Date(2026, 9, 24, 10, 0).getTime();
    const limited = (over: Partial<KanbanTask> = {}) =>
        task(1, "claimed", {
            holder: agent("Naki-2", "limited"),
            claimed_by: "Naki-2",
            claimed_by_uid: "uid-Naki-2",
            holder_unavailable: { state: "limited", title: "Usage limit reached", resets_at_ms: RESETS, since_ms: 1 },
            ...over,
        });

    it("says out of quota until the reset, or just out of quota with none, and puts the card in Needs you", () => {
        const t = limited();
        expect(columnOf(t)).toBe("needs");
        expect(needsReason(t, NOW)).toBe(`out of quota until ${formatResetTime(RESETS, NOW)}`);
        expect(needsReason(t, NOW)).toBe(quotaReason(RESETS, NOW));
        const noTime = limited({ holder_unavailable: { state: "limited", title: "", since_ms: 1 } });
        expect(needsReason(noTime)).toBe("out of quota");
        expect(quotaReason(null)).toBe("out of quota");
    });

    it("says needs sign-in for a signed-out holder", () => {
        const t = task(2, "claimed", { holder: agent("Loap-3", "signed_out") });
        expect([columnOf(t), needsReason(t)]).toEqual(["needs", "needs sign-in"]);
    });

    it("leaves a question the holder asked as the reason, and a working holder alone", () => {
        const asked = task(3, "blocked", { holder: agent("Naki-2", "limited"), card: { question: "which branch?" } as KanbanTask["card"] });
        expect(needsReason(asked)).toBe("asks: which branch?");
        expect(needsReason(task(4, "claimed", { holder: agent("Naki-2", "working") }))).toBeNull();
    });

    it("counts a stuck task once: only when no open account episode covers its holder", () => {
        const t = limited();
        const other = task(5, "failed");
        expect(needsCountOf([t, other])).toBe(2);
        const byPane = { agent_ids: [], block_ids: ["b-Naki-2"] };
        const byUid = { agent_ids: ["uid-Naki-2"], block_ids: [] };
        const unrelated = { agent_ids: ["uid-someone"], block_ids: ["b-someone"] };
        expect(needsCountOf([t, other], [byPane])).toBe(1);
        expect(needsCountOf([t, other], [byUid])).toBe(1);
        expect(needsCountOf([t, other], [unrelated])).toBe(2);
        // Covered or not, it keeps its reason and sits in Needs you.
        expect(columnOf(t)).toBe("needs");
    });

    it("counts every other reason even when the holder's account is in an episode", () => {
        const asked = task(6, "blocked", { holder: agent("Naki-2", "limited"), claimed_by_uid: "uid-Naki-2" });
        const failed = task(7, "failed");
        expect(needsCountOf([asked, failed], [{ agent_ids: ["uid-Naki-2"], block_ids: ["b-Naki-2"] }])).toBe(2);
    });
});

describe("the Backlog", () => {
    it("groups tasks by the agent they wait for, Anyone last, each in srv's claim order", () => {
        const tasks = [
            task(1, "open", { target_agent: "Naki", created_at: 3000 }),
            task(2, "open"),
            task(3, "open", { target_agent: "Loap-3", created_at: 2000 }),
            task(4, "held", { target_agent: "Loap-3", created_at: 1000 }),
            task(5, "open", { target_agent: "Loap-3", created_at: 500, card: { rank: 2500 } as KanbanTask["card"] }),
            task(6, "claimed", { target_agent: "Loap-3" }),
        ];
        const groups = backlogGroups(tasks, [agent("Loap-3", "working")]);
        // Naki is not running and carries no id, so the list keeps the spelling the task wrote.
        expect(groups.map((g) => g.label)).toEqual(["Loap-3", "Naki", "Anyone"]);
        expect(groups[1].key).toBe("Naki");
        expect(groups[0].tasks.map((t) => t.card.num)).toEqual([4, 3, 5]);
        expect(groups[0].agent?.state).toBe("working");
        expect(groups[1].agent).toBeUndefined();
    });

    /** The same groups either way the tasks are ordered. */
    function bothWays(tasks: KanbanTask[], agents: KanbanAgent[], check: (groups: ReturnType<typeof backlogGroups>) => void) {
        check(backlogGroups(tasks, agents));
        check(backlogGroups([...tasks].reverse(), agents));
    }

    it("puts a task for an agent and a drop on that agent's other name in one list", () => {
        const ada = { ...agent("demo-ada", "working"), display: "Ada" };
        const tasks = [
            task(1, "open", { target_agent: "demo-ada", target_agent_uid: ada.uid ?? "" }),
            task(2, "open", { target_agent: "Demo-Ada" }),
        ];
        bothWays(tasks, [ada], (groups) => {
            expect(groups.map((g) => [g.key, g.label])).toEqual([["demo-ada", "demo-ada"]]);
            expect(groups[0].tasks.map((t) => t.card.num)).toEqual([1, 2]);
        });
    });

    it("keeps a stopped agent's task off a running agent that only shares a display name", () => {
        const ada2 = { ...agent("ada-2", "working", "u-ada-2"), display: "Ada" };
        const live = task(2, "open", { target_agent: "ada-2", target_agent_uid: "u-ada-2" });
        const withUid = task(1, "open", { target_agent: "ada", target_agent_uid: "u-ada", target_agent_name: "Ada" });
        const withoutUid = task(1, "open", { target_agent: "ada", target_agent_name: "Ada" });
        for (const stopped of [withUid, withoutUid]) {
            bothWays([stopped, live], [ada2], (groups) => {
                expect(groups.map((g) => [g.key, g.label, g.agent?.name, g.tasks.map((t) => t.card.num)])).toEqual([
                    ["ada", "Ada", undefined, [1]],
                    ["ada-2", "ada-2", "ada-2", [2]],
                ]);
            });
        }
    });

    it("does not match a slug when the task's id and the running agent's id differ", () => {
        const live = { ...agent("ada", "working", "u-live"), display: "Ada" };
        const owned = task(1, "open", { target_agent: "ada", target_agent_uid: "u-live" });
        const stopped = task(2, "open", { target_agent: "Ada", target_agent_uid: "u-stopped", target_agent_name: "Stopped Ada" });
        bothWays([owned, stopped], [live], (groups) => {
            expect(groups).toHaveLength(2);
            const running = groups.find((g) => g.agent?.uid === "u-live");
            const other = groups.find((g) => g.tasks.some((t) => t.target_agent_uid === "u-stopped"));
            expect(running?.key).toBe("ada");
            expect(running?.tasks.map((t) => t.card.num)).toEqual([1]);
            expect(other?.key).toBe("Ada");
            expect(other?.label).toBe("Stopped Ada");
            expect(other?.agent).toBeUndefined();
            expect(other?.tasks.map((t) => t.card.num)).toEqual([2]);
        });
    });

    it("keeps two agents with similar names in their own lists", () => {
        const ada = { ...agent("demo-ada", "idle"), display: "Ada" };
        const adam = { ...agent("demo-adam", "idle"), display: "Adam" };
        const tasks = [
            task(1, "open", { target_agent: "demo-ada" }),
            task(2, "open", { target_agent: "Demo-Adam" }),
        ];
        bothWays(tasks, [ada, adam], (groups) => {
            expect(groups.map((g) => [g.key, g.label])).toEqual([
                ["demo-ada", "demo-ada"],
                ["demo-adam", "demo-adam"],
            ]);
        });
        // Names that differ only by case are two agents when the roster says so.
        const one = { ...agent("ada", "idle", "uid-ada-one"), display: "Ada One" };
        const two = { ...agent("Ada", "idle", "uid-ada-two"), display: "Ada Two" };
        bothWays(
            [
                task(3, "open", { target_agent: "ada", target_agent_uid: "uid-ada-one" }),
                task(4, "open", { target_agent: "Ada", target_agent_uid: "uid-ada-two" }),
            ],
            [one, two],
            (groups) => {
                expect(groups).toHaveLength(2);
                expect(new Set(groups.map((g) => g.agent?.uid))).toEqual(new Set(["uid-ada-one", "uid-ada-two"]));
                expect(groups.every((g) => g.key === g.agent?.name && g.label === g.key)).toBe(true);
            }
        );
    });

    it("groups both spellings of a stopped agent into one list", () => {
        const named = task(1, "open", { target_agent: "Demo-Ada", target_agent_uid: "u-ada", target_agent_name: "Ada" });
        const other = task(2, "open", { target_agent: "demo-ada" });
        bothWays([named, other], [], (groups) => {
            expect(groups).toHaveLength(1);
            expect(groups[0].key).toBe("Demo-Ada");
            expect(groups[0].label).toBe("Ada");
            expect(groups[0].agent).toBeUndefined();
            expect(groups[0].tasks.map((t) => t.card.num)).toEqual([1, 2]);
        });
        const lower = task(3, "open", { target_agent: "demo-ada", target_agent_name: "Ada" });
        const upper = task(4, "open", { target_agent: "Demo-Ada" });
        bothWays([lower, upper], [], (groups) => {
            expect(groups).toHaveLength(1);
            expect(groups[0].key).toBe("Demo-Ada");
            expect(groups[0].label).toBe("Ada");
            expect(groups[0].tasks.map((t) => t.card.num)).toEqual([3, 4]);
        });
    });

    it("keeps two ids with the same slug in their own lists", () => {
        const one = task(1, "open", { target_agent: "ada", target_agent_uid: "u-one", target_agent_name: "One" });
        const two = task(2, "open", { target_agent: "ada", target_agent_uid: "u-two", target_agent_name: "Two" });
        bothWays([one, two], [], (groups) => {
            expect(groups.map((g) => [g.key, g.label, g.tasks.map((t) => t.target_agent_uid)])).toEqual([
                ["ada", "One", ["u-one"]],
                ["ada", "Two", ["u-two"]],
            ]);
            expect(new Set(groups.map((g) => g.id)).size).toBe(2);
        });
    });

    it("keeps a list with no id distinct from the lists that share its slug", () => {
        const same = task(1, "open", { target_agent: "ada", target_agent_uid: "ada", target_agent_name: "Same" });
        const other = task(2, "open", { target_agent: "ada", target_agent_uid: "u-two", target_agent_name: "Two" });
        const loose = task(3, "open", { target_agent: "ada" });
        bothWays([same, other, loose], [], (groups) => {
            expect(groups).toHaveLength(3);
            expect(groups.every((g) => g.key === "ada")).toBe(true);
            expect(new Set(groups.map((g) => g.id)).size).toBe(3);
            const noUid = groups.find((g) => g.tasks.every((t) => !t.target_agent_uid));
            const named = groups.find((g) => g.tasks.some((t) => t.target_agent_uid === "ada"));
            expect(noUid?.tasks.map((t) => t.card.num)).toEqual([3]);
            expect(noUid?.id).not.toBe(named?.id);
        });
    });

    it("keeps a running agent's list off a stopped agent that wrote the same slug", () => {
        const live = { ...agent("ada", "working", "u-live"), display: "Ada" };
        const owned = task(1, "open", { target_agent: "ada", target_agent_uid: "u-live" });
        const stopped = task(2, "open", { target_agent: "ada", target_agent_uid: "u-stopped" });
        bothWays([owned, stopped], [live], (groups) => {
            expect(groups.map((g) => g.key)).toEqual(["ada", "ada"]);
            expect(new Set(groups.map((g) => g.id)).size).toBe(2);
            expect(groups.find((g) => g.agent)?.tasks.map((t) => t.card.num)).toEqual([1]);
            expect(groups.find((g) => !g.agent)?.tasks.map((t) => t.card.num)).toEqual([2]);
        });
    });

    it("matches an exact slug before a name that only differs by case", () => {
        const lower = { ...agent("ada", "idle", "uid-lower"), display: "Lower" };
        const upper = { ...agent("Ada", "idle", "uid-upper"), display: "Upper" };
        const asUpper = task(1, "open", { target_agent: "Ada" });
        const asLower = task(2, "open", { target_agent: "ada" });
        const neither = task(3, "open", { target_agent: "ada", target_agent_uid: "uid-other" });
        bothWays([asUpper], [lower, upper], (groups) => {
            expect(groups.map((g) => [g.key, g.agent?.uid])).toEqual([["Ada", "uid-upper"]]);
        });
        bothWays([asLower], [lower, upper], (groups) => {
            expect(groups.map((g) => [g.key, g.agent?.uid])).toEqual([["ada", "uid-lower"]]);
        });
        bothWays([neither, asLower, asUpper], [lower, upper], (groups) => {
            const other = groups.find((g) => g.tasks.some((t) => t.target_agent_uid === "uid-other"));
            expect(other?.agent).toBeUndefined();
            expect(other?.key).toBe("ada");
            expect(new Set(groups.filter((g) => g.agent).map((g) => g.agent?.uid))).toEqual(
                new Set(["uid-upper", "uid-lower"])
            );
            expect(new Set(groups.map((g) => g.id)).size).toBe(3);
        });
        const same = { ...agent("ada", "idle", "uid-same"), display: "Same" };
        const also = { ...agent("ada", "idle", "uid-also"), display: "Also" };
        const loose = task(4, "open", { target_agent: "ada" });
        bothWays([loose], [same, also], (groups) => {
            expect(groups).toHaveLength(1);
            expect(groups[0].agent).toBeUndefined();
            expect(groups[0].key).toBe("ada");
        });
        const owned = task(5, "open", { target_agent: "ada", target_agent_uid: "uid-same" });
        const other = task(6, "open", { target_agent: "ada", target_agent_uid: "uid-also" });
        bothWays([owned, other], [same, also], (groups) => {
            expect(groups.map((g) => [g.key, g.uid, g.agent?.uid, g.tasks.map((t) => t.card.num)])).toEqual([
                ["ada", "uid-also", "uid-also", [6]],
                ["ada", "uid-same", "uid-same", [5]],
            ]);
            expect(new Set(groups.map((g) => g.id)).size).toBe(2);
        });
    });

    it("still shows a task for an agent that is gone", () => {
        const groups = backlogGroups([task(1, "open", { target_agent: "retired-sam" })], []);
        expect(groups.map((g) => g.label)).toEqual(["retired-sam"]);
        expect(groups[0].agent).toBeUndefined();
        expect(groups[0].tasks.map((t) => t.card.num)).toEqual([1]);
    });

    it("puts higher priority first, as claim does", () => {
        const tasks = [task(1, "open"), task(2, "open", { priority: 5, created_at: 99_000 })];
        expect(columnTasks(tasks, "backlog").map((t) => t.card.num)).toEqual([2, 1]);
    });

    it("finds a rank between two tasks, or before or after one", () => {
        expect(rankBetween(1000, 2000)).toBe(1500);
        expect(rankBetween(1000, undefined)).toBe(2000);
        expect(rankBetween(undefined, 1000)).toBe(0);
    });
});

describe("untracked work", () => {
    it("is every agent at work that holds no task", () => {
        const agents = [agent("A", "working"), agent("B", "working"), agent("C", "idle"), agent("D", "waiting")];
        const tasks = [task(1, "claimed", { claimed_by: "B", claimed_by_uid: "uid-B" })];
        expect(untrackedAgents(agents, tasks).map((a) => a.name)).toEqual(["A", "D"]);
    });
});

describe("what a card says", () => {
    it("names who asked", () => {
        expect(
            requestedBy(
                task(1, "open", { card: { requested_by_kind: "operator", filed_by: "Loap-3" } as KanbanTask["card"] })
            )
        ).toBe("you, via Loap-3");
        expect(requestedBy(task(2, "open", { card: { requested_by_kind: "operator" } as KanbanTask["card"] }))).toBe(
            "you"
        );
        expect(
            requestedBy(
                task(3, "open", { card: { requested_by_kind: "agent", requested_by: "Naki" } as KanbanTask["card"] })
            )
        ).toBe("Naki");
    });

    it("counts the checklist and Review's load", () => {
        const done = { text: "a", status: "completed" };
        const todo = { text: "b", status: "pending" };
        expect(checklistProgress(task(1, "claimed", { card: { checklist: [done, todo] } as KanbanTask["card"] }))).toBe(
            "1/2"
        );
        expect(checklistProgress(task(2, "claimed"))).toBeNull();
        const r = reviewLoad(
            [
                task(1, "review", { updated_at: 1000, kind: "spec" }),
                task(2, "review", { updated_at: 4000 }),
                task(3, "open"),
                task(4, "claimed", {
                    updated_at: 6000,
                    holder: agent("Naki-2", "working"),
                    card: { pr_url: "#4" } as KanbanTask["card"],
                }),
            ],
            10_000
        );
        expect(r).toEqual({ count: 3, specs: 1, oldestMs: 9000 });
    });

    it("matches the search box on title, number, agent and repository", () => {
        const t = task(12, "open", {
            title: "Write the spec",
            target_agent: "Loap-3",
            card: { repo: "agentmuxai/agentmux" } as KanbanTask["card"],
        });
        expect(["#12", "12", "spec", "loap", "agentmux", ""].every((q) => matchesQuery(t, q))).toBe(true);
        expect(matchesQuery(t, "naki")).toBe(false);
    });

    it("splits the board into lanes by repository, busy ones first, no repository last", () => {
        const at = (num: number, state: TaskState, repo: string) =>
            task(num, state, { card: { repo } as KanbanTask["card"] });
        const lanes = repoLanes([
            at(1, "done", "a/old"),
            at(2, "open", "z/busy"),
            at(3, "open", ""),
            at(4, "claimed", "b/busy"),
            at(5, "review", "z/busy"),
        ]);
        expect(lanes.map((l) => [l.label, l.tasks.length])).toEqual([
            ["b/busy", 1],
            ["z/busy", 2],
            ["a/old", 1],
            ["No repository", 1],
        ]);
        expect(repoLabel("local:C:/work/my-tool")).toBe("my-tool");
    });

    it("reads Review's soft limit, off unless a positive number", () => {
        expect(reviewLimitOf({ "kanban:reviewlimit": 4 })).toBe(4);
        expect(reviewLimitOf({ "kanban:reviewlimit": 0 })).toBe(0);
        expect(reviewLimitOf({ "kanban:reviewlimit": "4" })).toBe(0);
        expect(reviewLimitOf(undefined)).toBe(0);
    });

    it("reads the section heading size, kept between 12 and 32 with 18 when it is not a number", () => {
        expect(headingSizeOf({ "kanban:headingsize": 20 })).toBe(20);
        expect(headingSizeOf({ "kanban:headingsize": 4 })).toBe(12);
        expect(headingSizeOf({ "kanban:headingsize": 99 })).toBe(32);
        expect(headingSizeOf({ "kanban:headingsize": 17.6 })).toBe(18);
        expect(headingSizeOf({ "kanban:headingsize": "20" })).toBe(18);
        expect(headingSizeOf(undefined)).toBe(18);
    });

    it("says what a task still waits for, and reads the numbers typed for it", () => {
        const after = [
            { id: "a", num: 3, title: "a", state: "claimed" as const },
            { id: "b", num: 4, title: "b", state: "done" as const },
            { id: "c", num: 5, title: "c", state: "cancelled" as const },
            { id: "d", num: 6, title: "d", state: "failed" as const },
        ];
        const t = task(7, "open", { card: { after } as unknown as KanbanTask["card"] });
        expect(waitingOn(t).map((a) => a.num)).toEqual([3, 6]);
        expect(waitingOn(task(8, "open"))).toEqual([]);
        expect(parseAfter(" #12, 15;#3 ")).toEqual(["12", "15", "3"]);
        expect(parseAfter("")).toEqual([]);
    });

    it("labels a PR link with its number", () => {
        expect(prLabel("https://github.com/agentmuxai/agentmux/pull/5248")).toBe("#5248");
        expect(prLabel("https://example.com/merge_requests/3")).toBe("PR");
    });
});

const OTHER_REPO = "The merged pull request is in another repository. If the work is done, accept this task yourself.";
const NO_REPO = "This card names no repository. If the work is done, accept this task yourself.";

function pull(repo: string, source: string, over: Partial<KanbanCardPr> = {}): KanbanCardPr {
    return {
        repo,
        number: 7,
        url: `https://github.com/${repo}/pull/7`,
        state: "merged",
        review: "none",
        checks: "none",
        updated_at: 1,
        source,
        ...over,
    };
}

function inReview(repo: string, prs: KanbanCardPr[], claimedByUid = "uid-a", claimedBy = ""): KanbanTask {
    return task(1, "review", {
        claimed_by: claimedBy,
        claimed_by_uid: claimedByUid,
        card: { repo, prs } as KanbanTask["card"],
    });
}

describe("a merged pull request of another repository", () => {
    it("says why the card stays when the agent who handed the task in did not link it", () => {
        const stayed = inReview("o/app", [pull("o/engine", "person")]);
        expect(columnOf(stayed)).toBe("review");
        expect(stayReason(stayed)).toBe(OTHER_REPO);
        expect(stayReason(inReview("o/app", [pull("o/engine", "event")]))).toBe(OTHER_REPO);
        expect(stayReason(inReview("o/app", [pull("o/engine", "read")]))).toBe(OTHER_REPO);
        expect(stayReason(inReview("o/app", [pull("o/engine", "holder", { linked_by: "uid-earlier" })]))).toBe(OTHER_REPO);
        expect(stayReason(inReview("local:/work/app", [pull("o/engine", "person")]))).toBe(OTHER_REPO);
    });

    it("says nothing when that agent linked it, or the pull request is the task's own", () => {
        expect(stayReason(inReview("o/app", [pull("o/engine", "holder")]))).toBeNull();
        expect(stayReason(inReview("o/app", [pull("o/engine", "hand_in")]))).toBeNull();
        expect(stayReason(inReview("o/app", [pull("o/engine", "person", { linked_by: "uid-a" })]))).toBeNull();
        expect(stayReason(inReview("o/app", [pull("o/app", "person")]))).toBeNull();
        expect(stayReason(inReview("", [pull("o/engine", "holder")]))).toBeNull();
        expect(stayReason(inReview("", [pull("o/engine", "hand_in")]))).toBeNull();
        expect(stayReason(inReview("", [pull("o/engine", "person", { linked_by: "uid-a" })]))).toBeNull();
        expect(stayReason(inReview("o/app", [pull("o/engine", "person", { linked_by: "-" })], ""))).toBeNull();
        expect(stayReason(inReview("o/app", [pull("o/engine", "holder", { linked_by: "Ada" })], "", "ada"))).toBeNull();
        expect(stayReason(inReview("o/app", [pull("o/engine", "person", { unlinked: true })]))).toBeNull();
        expect(stayReason(inReview("o/app", [pull("o/engine", "person", { state: "open" })]))).toBeNull();
        expect(stayReason(task(2, "done", { card: { repo: "o/app", prs: [pull("o/engine", "person")] } as KanbanTask["card"] }))).toBeNull();
        const oneCounts = inReview("o/app", [pull("o/engine", "person"), pull("o/other", "holder", { number: 8 })]);
        expect(stayReason(oneCounts)).toBeNull();
        const ownAndOpen = inReview("o/app", [pull("o/app", "person"), pull("o/engine", "event", { number: 12, state: "open" })]);
        expect(stayReason(ownAndOpen)).toBeNull();
    });

    it("says why a card with no repository stays, and when another pull request is unfinished", () => {
        expect(stayReason(inReview("", [pull("o/engine", "person")]))).toBe(NO_REPO);
        expect(stayReason(inReview("", [pull("o/engine", "event")]))).toBe(NO_REPO);
        expect(stayReason(inReview("", [pull("o/engine", "holder", { linked_by: "uid-earlier" })]))).toBe(NO_REPO);
        expect(stayReason(inReview("  ", [pull("o/engine", "person")]))).toBe(NO_REPO);
        const open = pull("o/app", "event", { number: 12, state: "open" });
        expect(stayReason(inReview("", [pull("o/engine", "holder"), open]))).toBe(NO_REPO);
        // The open one is the task's own: its merge accepts the task, so nothing is asked.
        expect(stayReason(inReview("o/app", [pull("o/engine", "holder"), open]))).toBeNull();
        const third = pull("o/docs", "event", { number: 13, state: "open" });
        expect(stayReason(inReview("o/app", [pull("o/engine", "holder"), third]))).toBe(OTHER_REPO);
        const closed = pull("o/app", "event", { number: 12, state: "closed" });
        expect(stayReason(inReview("o/app", [pull("o/engine", "holder"), closed]))).toBe(OTHER_REPO);
        const gone = pull("o/app", "event", { number: 12, state: "open", unlinked: true });
        expect(stayReason(inReview("o/app", [pull("o/engine", "holder"), gone]))).toBeNull();
        expect(stayReason(inReview("o/app", [pull("o/engine", "holder", { linked_by: "ada" })], "", "bee"))).toBe(OTHER_REPO);
        expect(stayReason(inReview("o/app", [pull("o/engine", "person", { linked_by: "-" })]))).toBe(OTHER_REPO);
    });

    it("says nothing while the task's own pull request is still open, since its merge accepts the task", () => {
        const needed = pull("o/engine", "person");
        const own = (over: Partial<KanbanCardPr>) => pull("o/app", "holder", { number: 8, ...over });
        expect(stayReason(inReview("o/app", [own({ state: "open" }), needed]))).toBeNull();
        // One that was closed, or taken off the card, will not merge.
        expect(stayReason(inReview("o/app", [own({ state: "closed" }), needed]))).toBe(OTHER_REPO);
        expect(stayReason(inReview("o/app", [own({ state: "open", unlinked: true }), needed]))).toBe(OTHER_REPO);
    });
});

describe("collapsed columns", () => {
    it("reads the pane's list as column ids, once each, in column order", () => {
        expect(parseCollapsed(["review", "backlog", "review", "nonsense", 7])).toEqual(["backlog", "review"]);
        expect(parseCollapsed(undefined)).toEqual([]);
        expect(parseCollapsed("review")).toEqual([]);
    });

    it("toggles a column in and out", () => {
        expect(toggleCollapsed([], "review")).toEqual(["review"]);
        expect(toggleCollapsed(["review", "backlog"], "review")).toEqual(["backlog"]);
        expect(toggleCollapsed(["review"], "backlog")).toEqual(["backlog", "review"]);
    });

    it("counts a column's tasks, the ones on hold and the oldest", () => {
        const tasks = [task(1, "held"), task(2, "open"), task(3, "held")];
        expect(columnStats(tasks, 10_000)).toEqual({ count: 3, held: 2, oldestMs: 9_000 });
        expect(columnStats(tasks, 10_000, 2).count).toBe(5);
        expect(columnStats([], 10_000, 1)).toEqual({ count: 1, held: 0, oldestMs: 0 });
    });

    it("takes a dropped card on the waiting columns only", () => {
        expect(takesDrops("backlog")).toBe(true);
        expect(takesDrops("specd")).toBe(true);
        expect(takesDrops("review")).toBe(false);
        expect(takesDrops("merged")).toBe(false);
    });
});

describe("finding a card by its pull requests", () => {
    const prs = [
        { repo: "o/r", number: 77, state: "open", waits_on: "reviewer", unlinked: false },
        { repo: "o/r", number: 5, state: "merged", waits_on: "none", unlinked: false },
        { repo: "o/r", number: 9, state: "open", waits_on: "author", unlinked: true },
    ];
    const t = task(12, "claimed", { card: { repo: "o/r", branch: "pell/card-flow", prs } as unknown as KanbanTask["card"] });

    it("matches the search on a pull request's number, its owner/repo#number and the branch", () => {
        expect(["77", "#77", "o/r#77", "5", "card-flow"].every((q) => matchesQuery(t, q))).toBe(true);
        expect(matchesQuery(t, "9"), "a pull request taken off the card").toBe(false);
        expect(matchesQuery(t, "78")).toBe(false);
    });

    it("filters on who an open pull request waits on, or on having one open", () => {
        expect(matchesWaits(t.card, "")).toBe(true);
        expect(matchesWaits(t.card, "open")).toBe(true);
        expect(matchesWaits(t.card, "reviewer")).toBe(true);
        expect(matchesWaits(t.card, "author"), "the author's pull request was taken off").toBe(false);
        expect(matchesWaits(task(1, "open").card, "open")).toBe(false);
    });
});
