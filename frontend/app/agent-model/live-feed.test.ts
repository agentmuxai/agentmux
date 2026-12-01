// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { initialState } from "../store/agent-document/types";
import { update } from "../store/agent-document/reducer";
import {
    blocksRollOff,
    feedOverLimits,
    feedSize,
    sizeAtBudget,
    LIVE_FEED_DEFAULT_TURNS,
    LIVE_FEED_MAX_FINISHED_BYTES,
    LIVE_FEED_MAX_ROWS,
    liveFeedSupported,
    planRollOff,
    resolveLiveFeedTurns,
    splitTurns,
    startsTurn,
} from "./live-feed";
import type { DocumentNode, ShellNode, ToolNode } from "./types";

const user = (id: string): DocumentNode => ({ type: "user_message", id, message: id, timestamp: 0 });
const md = (id: string, content = "x"): DocumentNode => ({ type: "markdown", id, content }) as DocumentNode;
const tool = (id: string, extra: Partial<ToolNode> = {}): DocumentNode =>
    ({ type: "tool", id, tool: "Read", status: "success", params: {}, ...extra }) as ToolNode;
const shell = (id: string): DocumentNode => ({ type: "shell", id, status: "exited" }) as unknown as ShellNode;

/** `n` turns: u{i}, a{i} (answer). The last is the turn in flight. */
function turns(n: number): DocumentNode[] {
    const out: DocumentNode[] = [];
    for (let i = 0; i < n; i++) out.push(user(`u${i}`), md(`a${i}`));
    return out;
}
const ids = (nodes: readonly DocumentNode[]) => nodes.map((n) => n.id);
const none = new Set<string>();

describe("splitTurns", () => {
    it("starts a turn at every user_message, with a leading turn before the first", () => {
        const nodes = [md("intro"), user("u0"), md("a0"), user("u1")];
        expect(splitTurns(nodes)).toEqual([
            { start: 0, end: 1 },
            { start: 1, end: 3 },
            { start: 3, end: 4 },
        ]);
        expect(splitTurns([])).toEqual([]);
    });
});

describe("planRollOff", () => {
    it("by default keeps every finished turn that fits the size budget", () => {
        // No turn limit: 200 small finished turns all stay.
        const nodes = turns(201);
        expect(planRollOff(nodes, { keepTurns: LIVE_FEED_DEFAULT_TURNS, visibleIds: none, pinned: true })).toBeNull();
    });

    it("rolls off the oldest turns once the finished turns exceed the size budget", () => {
        // 4 finished turns of ~1 MB each plus one in flight, with a 2.5 MB budget.
        const big = (i: number) => md(`a${i}`, "x".repeat(1_000_000));
        const nodes: DocumentNode[] = [];
        for (let i = 0; i < 5; i++) nodes.push(user(`u${i}`), big(i));
        const plan = planRollOff(nodes, {
            keepTurns: LIVE_FEED_DEFAULT_TURNS,
            maxFinishedBytes: 2_500_000,
            visibleIds: none,
            pinned: true,
        })!;
        // Turns 2 and 3 fit; 0 and 1 go.
        expect(plan.ranges).toEqual([{ start: 0, end: 4, turns: 2 }]);
    });

    it("rolls off the oldest turns once the finished turns exceed the row cap", () => {
        const nodes = turns(11); // 10 finished turns of 2 rows each, + 1 in flight
        const plan = planRollOff(nodes, { keepTurns: LIVE_FEED_DEFAULT_TURNS, maxRows: 9, visibleIds: none, pinned: true })!;
        // 4 turns (8 rows) fit under 9; the 6 oldest go.
        expect(plan.turns).toBe(6);
        expect(plan.ranges).toEqual([{ start: 0, end: 12, turns: 6 }]);
    });

    it("always keeps at least one finished turn, even over budget", () => {
        const nodes = [user("u0"), md("a0", "x".repeat(3_000_000)), user("u1"), md("a1")];
        expect(planRollOff(nodes, { keepTurns: LIVE_FEED_DEFAULT_TURNS, maxFinishedBytes: 1_000_000, visibleIds: none, pinned: true })).toBeNull();
    });

    it("defaults to a 1 MB budget and a 20,000-row cap", () => {
        expect(LIVE_FEED_MAX_FINISHED_BYTES).toBe(1_000_000);
        expect(LIVE_FEED_MAX_ROWS).toBe(20_000);
    });

    it("keeps the turn in flight plus the newest K finished turns while pinned", () => {
        const nodes = turns(8); // 7 finished + 1 in flight
        const plan = planRollOff(nodes, { keepTurns: 3, visibleIds: none, pinned: true })!;
        expect(plan.turns).toBe(4);
        expect(plan.ranges).toEqual([{ start: 0, end: 8, turns: 4 }]);
    });

    it("does nothing when there is nothing beyond K", () => {
        expect(planRollOff(turns(4), { keepTurns: 3, visibleIds: none, pinned: true })).toBeNull();
        expect(planRollOff(turns(1), { keepTurns: 1, visibleIds: none, pinned: true })).toBeNull();
    });

    it("keeps any turn with a node on screen", () => {
        const nodes = turns(8);
        const plan = planRollOff(nodes, { keepTurns: 3, visibleIds: new Set(["a1"]), pinned: true })!;
        // turn 1 (u1,a1) stays; 0, 2, 3 go
        expect(plan.ranges).toEqual([
            { start: 0, end: 2, turns: 1 },
            { start: 4, end: 8, turns: 2 },
        ]);
    });

    it("keeps a blocked turn without stopping the turns around it", () => {
        const nodes = turns(8);
        nodes.splice(5, 0, shell("sh")); // inside turn 2
        const plan = planRollOff(nodes, { keepTurns: 3, visibleIds: none, pinned: true })!;
        expect(plan.blockedTurns).toBe(1);
        expect(plan.turns).toBe(3);
        const kept = nodes.filter((_, i) => !plan.ranges.some((r) => i >= r.start && i < r.end));
        expect(ids(kept).slice(0, 3)).toEqual(["u2", "sh", "a2"]);
    });

    it("rolls off a turn with an answered question like any other", () => {
        const nodes = turns(8);
        nodes.splice(1, 0, tool("ask", { tool: "Other", answerText: "A", questionText: "Q?" }));
        const plan = planRollOff(nodes, { keepTurns: 3, visibleIds: none, pinned: true })!;
        expect(plan.blockedTurns).toBe(0);
        expect(plan.ranges[0].start).toBe(0);
    });

    it("keeps a turn with a node still in progress", () => {
        const nodes = turns(8);
        nodes.splice(1, 0, tool("t-running", { status: "running" }));
        const plan = planRollOff(nodes, { keepTurns: 3, visibleIds: none, pinned: true })!;
        expect(plan.ranges[0].start).toBeGreaterThan(0);
    });

    it("while scrolled up, removes only turns below what is being read", () => {
        const nodes = turns(10);
        // Reading turn 2 (nodes 4,5); turns 3..5 are below it and older than
        // the newest 3 finished (6,7,8); turns 0,1 are above and wait.
        const plan = planRollOff(nodes, { keepTurns: 3, visibleIds: new Set(["u2", "a2"]), pinned: false })!;
        expect(plan.ranges).toEqual([{ start: 6, end: 12, turns: 3 }]);
    });

    it("while scrolled up over the turn in flight, removes nothing", () => {
        const nodes = turns(10);
        expect(planRollOff(nodes, { keepTurns: 3, visibleIds: new Set(["u9"]), pinned: false })).toBeNull();
        expect(planRollOff(nodes, { keepTurns: 3, visibleIds: none, pinned: false })).toBeNull();
    });

    it("caps kept finished turns by size, keeping at least one", () => {
        const big = "y".repeat(400_000);
        const nodes = [user("u0"), md("a0"), user("u1"), md("a1", big), user("u2"), md("a2", big), user("u3"), md("a3", big), user("u4")];
        const plan = planRollOff(nodes, { keepTurns: 3, visibleIds: none, pinned: true, maxFinishedBytes: 1_000_000 })!;
        // a3 and a2 fit (~800 KB), a1 would exceed 1 MB: turns 0 and 1 go
        expect(plan.ranges).toEqual([{ start: 0, end: 4, turns: 2 }]);

        const tiny = planRollOff(nodes, { keepTurns: 3, visibleIds: none, pinned: true, maxFinishedBytes: 10 })!;
        // still keeps one finished turn (u3,a3)
        expect(tiny.ranges).toEqual([{ start: 0, end: 6, turns: 3 }]);
    });
});

describe("blocksRollOff", () => {
    it("blocks in-pane shells, not tools (answered questions included) or decorations", () => {
        expect(blocksRollOff(shell("s"))).toBe(true);
        // The answer is in the transcript as the tool's result; only its
        // styled rendering is optimistic, and those fields never clear.
        expect(blocksRollOff(tool("q", { answerText: "yes", questionText: "ok?" }))).toBe(false);
        expect(blocksRollOff(tool("t"))).toBe(false);
        expect(blocksRollOff(md("stderr-1"))).toBe(false);
        expect(blocksRollOff(user("u"))).toBe(false);
    });
});

describe("settings and providers", () => {
    it("resolves the kept-turn count: unset means no turn limit", () => {
        expect(LIVE_FEED_DEFAULT_TURNS).toBe(Number.POSITIVE_INFINITY);
        expect(resolveLiveFeedTurns(5)).toBe(5);
        expect(resolveLiveFeedTurns(0)).toBe(LIVE_FEED_DEFAULT_TURNS);
        expect(resolveLiveFeedTurns(2.5)).toBe(LIVE_FEED_DEFAULT_TURNS);
        expect(resolveLiveFeedTurns(undefined)).toBe(LIVE_FEED_DEFAULT_TURNS);
    });

    it("the settings schema advertises no turn default (size bounds the pane)", () => {
        // agent:livefeedturns is an optional cap; unset is "no limit", which a
        // JSON schema default can't express, so the schema must not claim one.
        const schema = JSON.parse(
            readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../../../schema/settings.json"), "utf8")
        );
        const find = (o: unknown): unknown => {
            if (!o || typeof o !== "object") return undefined;
            const rec = o as Record<string, unknown>;
            if ("agent:livefeedturns" in rec) return rec["agent:livefeedturns"];
            for (const v of Object.values(rec)) {
                const hit = find(v);
                if (hit !== undefined) return hit;
            }
            return undefined;
        };
        expect((find(schema) as { default?: number } | undefined)?.default).toBeUndefined();
    });

    it("rolls off only for providers whose transcript holds the user's messages", () => {
        // Both Claude controllers write the user's message to the transcript;
        // so does the per-turn subprocess controller for Codex and Kimi
        // (and for the history of an agent on a harness AgentMux no longer offers, in its own format).
        expect(liveFeedSupported("claude-stream-json")).toBe(true);
        expect(liveFeedSupported("gemini-json")).toBe(true);
        expect(liveFeedSupported("codex-json")).toBe(true);
        expect(liveFeedSupported("kimi-stream-json")).toBe(true);
        expect(liveFeedSupported("agy-stream-json")).toBe(true);
        expect(liveFeedSupported("acp")).toBe(false);
        // The Codex app-server controller keeps codex-json but never writes
        // the user's message to the transcript.
        expect(liveFeedSupported("codex-json", "app-server")).toBe(false);
        expect(liveFeedSupported("codex-json", "subprocess")).toBe(true);
        expect(liveFeedSupported(undefined)).toBe(false);
    });
});

describe("RollOff reducer command", () => {
    const loaded = (nodes: DocumentNode[]) =>
        update(initialState(), { type: "HistoryLoaded", nodes }).state;

    it("removes the planned turns and keeps the id set and index in lockstep", () => {
        const state = loaded(turns(8));
        const { state: next, events } = update(state, {
            type: "RollOff",
            keepTurns: 3,
            visibleIds: none,
            pinned: true,
        });
        expect(ids(next.nodes)).toEqual(["u4", "a4", "u5", "a5", "u6", "a6", "u7", "a7"]);
        expect([...next.nodeIdSet].sort()).toEqual(ids(next.nodes).sort());
        next.nodes.forEach((n, i) => expect(next.nodeIndexById.get(n.id)).toBe(i));
        expect(events).toEqual([
            { type: "turns-rolled-off", removedCount: 8, turns: 4, blockedTurns: 0, prefixTurns: 4, gapsBefore: [] },
        ]);
    });

    it("reports where a middle range was removed, for the gap row", () => {
        const nodes = turns(8);
        nodes.splice(5, 0, shell("sh")); // turn 2 is blocked
        const { events } = update(loaded(nodes), { type: "RollOff", keepTurns: 3, visibleIds: none, pinned: true });
        expect(events[0]).toMatchObject({ prefixTurns: 2, gapsBefore: ["u4"], turns: 3 });
    });

    it("is a no-op with no events when nothing may go", () => {
        const state = loaded(turns(3));
        const res = update(state, { type: "RollOff", keepTurns: 3, visibleIds: none, pinned: true });
        expect(res.state).toBe(state);
        expect(res.events).toEqual([]);
    });

    it("drops a late update for a rolled-off node instead of re-adding it", () => {
        const state = update(loaded(turns(8)), { type: "RollOff", keepTurns: 3, visibleIds: none, pinned: true }).state;
        const { state: after } = update(state, {
            type: "StreamFlush",
            newNodes: [],
            updatedNodes: [md("a0", "late")],
        } as never);
        expect(after.nodeIdSet.has("a0")).toBe(false);
        expect(ids(after.nodes)[0]).toBe("u4");
    });
});

describe("feedOverLimits (Codex on #4121)", () => {
    it("fires on rows or bytes even with no turn cap", () => {
        expect(feedOverLimits(turns(10), LIVE_FEED_DEFAULT_TURNS)).toBe(false);
        // Bytes: a finished turn over 1.1× the budget.
        const huge: DocumentNode[] = [
            user("u0"),
            ...Array.from({ length: 10 }, (_, i) => md(`a${i}`, "x".repeat(1_900_000))),
            user("u1"),
        ];
        expect(feedOverLimits(huge, LIVE_FEED_DEFAULT_TURNS)).toBe(true);
        // Nodes over 2 MB count in full (Codex P2 on #4121): seven 10 MB nodes
        // are 70 MB, not 14.
        const big: DocumentNode[] = [
            user("u0"),
            ...Array.from({ length: 7 }, (_, i) => md(`b${i}`, "x".repeat(10_000_000))),
            user("u1"),
        ];
        expect(feedOverLimits(big, LIVE_FEED_DEFAULT_TURNS)).toBe(true);
        // Rows: more than the row cap.
        const many: DocumentNode[] = Array.from({ length: LIVE_FEED_MAX_ROWS + 1 }, (_, i) => md(`m${i}`));
        expect(feedOverLimits(many, LIVE_FEED_DEFAULT_TURNS)).toBe(true);
    });

    it("still honours an explicit turn cap", () => {
        expect(feedOverLimits(turns(10), 3)).toBe(true);
        expect(feedOverLimits(turns(6), 3)).toBe(false);
    });
});

describe("sizeAtBudget: when scrolling up stops paging older turns in", () => {
    it("is false under the budget and true once the feed holds it, with no headroom", () => {
        expect(sizeAtBudget(feedSize(turns(10)), LIVE_FEED_DEFAULT_TURNS)).toBe(false);
        const near: DocumentNode[] = [user("u0"), md("a0", "x".repeat(900_000))];
        expect(sizeAtBudget(feedSize(near), LIVE_FEED_DEFAULT_TURNS)).toBe(false);
        // At the budget, not 1.1x over it like feedOverLimits: a page that
        // reached the budget would only roll off again.
        const full: DocumentNode[] = [user("u0"), md("a0", "x".repeat(1_000_000))];
        expect(sizeAtBudget(feedSize(full), LIVE_FEED_DEFAULT_TURNS)).toBe(true);
        expect(feedOverLimits(full, LIVE_FEED_DEFAULT_TURNS)).toBe(false);
    });

    it("counts rows and an explicit turn cap too", () => {
        const many: DocumentNode[] = Array.from({ length: LIVE_FEED_MAX_ROWS }, (_, i) => md(`m${i}`));
        expect(sizeAtBudget(feedSize(many), LIVE_FEED_DEFAULT_TURNS)).toBe(true);
        expect(sizeAtBudget(feedSize(turns(4)), 3)).toBe(true);
        expect(sizeAtBudget(feedSize(turns(3)), 3)).toBe(false);
    });
});

// SPEC_AGENT_PANE_TOOL_OUTPUT_RETENTION_2026_10_13.md §2.2.
describe("startsTurn: jekts and incoming agent messages start turns", () => {
    const jekt = (id: string) => ({ type: "jekt_message", id, from: "a", to: "b", message: id }) as unknown as DocumentNode;
    const agentMsg = (id: string, direction: "incoming" | "outgoing") =>
        ({ type: "agent_message", id, from: "a", to: "b", message: id, method: "mux", direction }) as unknown as DocumentNode;
    const md = (id: string) => ({ type: "markdown", id, content: id }) as unknown as DocumentNode;

    it("a user message, a jekt and an incoming agent message start a turn; an outgoing one doesn't", () => {
        expect(startsTurn(user("u"))).toBe(true);
        expect(startsTurn(jekt("j"))).toBe(true);
        expect(startsTurn(agentMsg("in", "incoming"))).toBe(true);
        expect(startsTurn(agentMsg("out", "outgoing"))).toBe(false);
        expect(startsTurn(md("m"))).toBe(false);
    });

    it("a signed schedule, task, supervisor or service message, and an Earlier message, start a turn; AgentMux's own note does not", () => {
        const note = (over: object) => ({ type: "system_note", id: "n", text: "x", ...over }) as unknown as DocumentNode;
        for (const kind of ["schedule", "task", "supervisor", "service", "agent"]) expect(startsTurn(note({ origin: { kind } }))).toBe(true);
        expect(startsTurn(note({ source: "earlier" }))).toBe(true);
        expect(startsTurn(note({ source: "cli" }))).toBe(true);
        expect(startsTurn(note({ origin: { kind: "system" } }))).toBe(false);
        expect(startsTurn(note({}))).toBe(false);
        // An agent driven by a schedule is a turn per fire, not one unbroken turn.
        const nodes = [note({ origin: { kind: "schedule" } }), md("a"), note({ origin: { kind: "schedule" } }), md("b")];
        expect(splitTurns(nodes)).toEqual([{ start: 0, end: 2 }, { start: 2, end: 4 }]);
    });

    it("an agent driven by jekts after one user message gets one turn per jekt", () => {
        const nodes = [user("u0"), md("a"), jekt("j1"), md("b"), agentMsg("out", "outgoing"), jekt("j2"), md("c")];
        expect(splitTurns(nodes)).toEqual([
            { start: 0, end: 2 },
            { start: 2, end: 5 },
            { start: 5, end: 7 },
        ]);
        expect(feedSize(nodes).turns).toBe(3);
    });

    it("feedSize reports the bytes of the turn in flight apart from the whole", () => {
        const big = (id: string, n: number) => ({ type: "markdown", id, content: "x".repeat(n) }) as unknown as DocumentNode;
        const nodes = [user("u0"), big("a", 5000), user("u1"), big("b", 700), big("c", 300)];
        const s = feedSize(nodes);
        expect(s.lastTurnBytes).toBeGreaterThanOrEqual(1000);
        expect(s.lastTurnBytes).toBeLessThan(s.bytes);
        // With no turn start at all the whole feed is the turn.
        const lone = feedSize([big("z", 900)]);
        expect(lone.lastTurnBytes).toBe(lone.bytes);
    });
});
