// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A card's token line: the counts srv sent, in words, with every gap named and nothing priced.

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";

import { causeWords, DrawerTokens, kindRows, stageBar, stageWords, tokenLine, worthALook } from "./kanban-tokens";
import type { KanbanCardFields, KanbanCardTokens, KanbanTokensDetail } from "./kanban-types";

const tokens = (over: Partial<KanbanCardTokens> = {}): KanbanCardTokens => ({
    total: 1_200_000,
    fresh_input: 80_000,
    cache_read: 1_000_000,
    cache_write: 90_000,
    output: 30_000,
    cache_hit: 0.94,
    calls: 310,
    final: false,
    ...over,
});

const card = (t?: KanbanCardTokens): KanbanCardFields => ({ tokens: t }) as KanbanCardFields;

afterEach(cleanup);

describe("tokenLine", () => {
    it("shows nothing for an older srv that sends no tokens", () => {
        expect(tokenLine(card())).toBeNull();
        const { container } = render(() => <DrawerTokens card={card()} />);
        expect(container.querySelector("[data-testid='kanban-tokens']")).toBeNull();
    });

    it("gives the total, the kinds that have a count and the cache hit rate", () => {
        const v = tokenLine(card(tokens()))!;
        expect(v.total).toBe("1.2M tokens");
        expect(v.kinds).toEqual(["fresh input 80k", "cache read 1.0M", "cache write 90k", "output 30k"]);
        expect(v.cacheHit).toBe("cache hit 94%");
        expect(v.final).toBe(false);
    });

    it("lists thinking only where the provider reports it", () => {
        expect(tokenLine(card(tokens({ thinking: 12_000 })))!.kinds).toContain("thinking 12k");
        expect(tokenLine(card(tokens()))!.kinds.some((k) => k.startsWith("thinking"))).toBe(false);
    });

    it("says no tokens counted yet, not zeros, for a task with no spend", () => {
        const v = tokenLine(card(tokens({ total: 0, fresh_input: 0, cache_read: 0, cache_write: 0, output: 0, cache_hit: null, calls: 0 })))!;
        expect(v.empty).toBe(true);
        expect(v.total).toBe("No tokens counted yet");
        expect(v.kinds).toEqual([]);
        expect(v.cacheHit).toBe("");
        expect(v.notes).toEqual([]);
    });

    it("names what is not in the figure: overhead, outside review, unmeasured agents and a lower bound", () => {
        const v = tokenLine(card(tokens({ not_measured: ["Gemma", "Quill"], outside_review_rounds: 3, lower_bound: true })))!;
        expect(v.total).toBe("at least 1.2M tokens");
        expect(v.notes).toContain("Agent overhead (messages, routing) is not in this.");
        expect(v.notes).toContain("Outside review: 3 rounds, tokens not counted");
        expect(v.notes.some((n) => n.includes("Gemma, Quill"))).toBe(true);
        expect(v.notes.some((n) => n.startsWith("At least this many"))).toBe(true);
    });

    it("keeps the final figure and shows later spend as its own line", () => {
        const v = tokenLine(card(tokens({ final: true, after_release: 12_000 })))!;
        expect(v.final).toBe(true);
        expect(v.notes[0]).toBe("+12k after release");
        const { container } = render(() => <DrawerTokens card={card(tokens({ final: true, after_release: 12_000 }))} />);
        expect(container.textContent).toContain("final");
        expect(container.textContent).toContain("+12k after release");
    });

    it("words later spend by how the task closed: cancelled, failed, or released", () => {
        const late = { final: true, after_release: 12_000 };
        expect(tokenLine(card(tokens({ ...late, closed_as: "cancelled" })))!.notes[0]).toBe("+12k after it was cancelled");
        expect(tokenLine(card(tokens({ ...late, closed_as: "failed" })))!.notes[0]).toBe("+12k after it failed");
        expect(tokenLine(card(tokens(late)))!.notes[0]).toBe("+12k after release");
    });

    it("never shows a money figure", () => {
        const { container } = render(() => <DrawerTokens card={card(tokens({ not_measured: ["Gemma"], outside_review_rounds: 2 }))} />);
        expect(container.textContent).not.toMatch(/[$€£]|usd|dollar|price/i);
    });
});

const detail = (over: Partial<KanbanTokensDetail> = {}): KanbanTokensDetail => ({
    stages: [
        { name: "review", total: 200_000, calls: 40 },
        { name: "progress", total: 800_000, calls: 200 },
        { name: "backlog", total: 20_000, calls: 5 },
    ],
    causes: [
        { name: "tool:Read", total: 500_000, calls: 90 },
        { name: "rebuilt", total: 300_000, calls: 30 },
        { name: "user", total: 100_000, calls: 20 },
    ],
    agents: [
        { name: "Loap claude-opus", total: 900_000, calls: 220 },
        { name: "Tansy claude-sonnet", total: 120_000, calls: 25 },
    ],
    waste: {
        rework_rounds: 2,
        ci_rounds: 1,
        outside_review_rounds: 0,
        repeated_reads: 4,
        compactions: 2,
        rebuilt_calls: 30,
        rebuilt_tokens: 300_000,
        total_tokens: 1_020_000,
        tools: [
            { tool: "Bash", calls: 50, total: 90_000, largest: 40_000 },
            { tool: "Read", calls: 90, total: 500_000, largest: 120_000 },
            { tool: "Grep", calls: 10, total: 5_000, largest: 0 },
        ],
    },
    ...over,
});

describe("the stage bar, breakdowns and worth a look", () => {
    it("draws the stages in the board's order with the board's words, shares adding to the list", () => {
        const bar = stageBar(detail());
        expect(bar.map((b) => b.label)).toEqual(["Backlog", "In progress", "Review"]);
        expect(bar.map((b) => b.pct)).toEqual([2, 78, 20]);
        expect(bar[1].key).toBe("progress");
    });

    it("keeps a stage id it does not know as srv sent it, and drops one with no tokens", () => {
        const bar = stageBar(detail({ stages: [{ name: "somewhere", total: 10, calls: 1 }, { name: "review", total: 0, calls: 0 }] }));
        expect(bar.map((b) => b.label)).toEqual(["somewhere"]);
    });

    it("names a stage by the board's own stage set, falling back to the built-in names", () => {
        const stages = [
            { id: "todo", name: "To do", colour: "muted", takes: ["backlog", "research", "specd"] },
            { id: "doing", name: "Doing", colour: "active", takes: ["progress", "needs", "review"] },
            { id: "done", name: "Done", colour: "done", takes: ["merged", "released"] },
        ] as never;
        expect(stageBar(detail(), stages).map((b) => b.label)).toEqual(["To do", "Doing", "Doing"]);
        expect(stageWords("progress")).toBe("In progress");
    });

    it("words a cause, naming the tool for a tool answer", () => {
        expect(causeWords("tool:Read")).toBe("a Read answer");
        expect(causeWords("rebuilt")).toBe("rebuilt after a compaction");
        expect(causeWords("user")).toBe("the person's prompt");
        expect(causeWords("odd")).toBe("odd");
    });

    it("splits the card's own buckets by kind", () => {
        const rows = kindRows(tokens());
        expect(rows.map((r) => r.label)).toEqual(["fresh input", "cache read", "cache write", "output"]);
        expect(rows.reduce((n, r) => n + r.pct, 0)).toBeGreaterThanOrEqual(99);
    });

    it("lists only what srv counted above zero, the three largest tool answers first", () => {
        const look = worthALook(detail());
        expect(look).toContain("Sent back and reworked 2 times");
        expect(worthALook(detail({ waste: { ...detail().waste, rework_rounds: 1, ci_rounds: 1, repeated_reads: 1, compactions: 1 } }))).toEqual(expect.arrayContaining(["Sent back and reworked 1 time", "CI round: 1", "The same read was repeated 1 time"]));
        expect(look).toContain("CI round: 1");
        expect(look).toContain("The same read was repeated 4 times");
        expect(look).toContain("2 compactions; 29% of the tokens rebuilt the context after them");
        expect(look).toContain("Largest tool answers: Read 120k, Bash 40k");
        const quiet = detail({ waste: { ...detail().waste, rework_rounds: 0, ci_rounds: 0, repeated_reads: 0, compactions: 0, tools: [] } });
        expect(worthALook(quiet)).toEqual([]);
    });
});

describe("DrawerTokens with a task's detail", () => {
    it("shows the bar, the tabs and the list, and switches the breakdown", () => {
        const { container, getByRole } = render(() => <DrawerTokens card={card(tokens())} detail={detail()} />);
        expect(container.querySelectorAll(".kanban-tokens__seg").length).toBeGreaterThan(0);
        expect(container.textContent).toContain("Loap claude-opus");
        expect(container.textContent).toContain("Worth a look");
        fireEvent.click(getByRole("tab", { name: "By cause" }));
        expect(container.textContent).toContain("a Read answer");
        expect(container.textContent).not.toContain("Loap claude-opus");
        fireEvent.click(getByRole("tab", { name: "By kind" }));
        expect(container.textContent).toContain("cache read");
    });

    it("shows only the line for an older srv with no detail, and none of it for a task with no spend", () => {
        const { container } = render(() => <DrawerTokens card={card(tokens())} />);
        expect(container.querySelector(".kanban-tokens__tabs")).toBeNull();
        cleanup();
        const none = card(tokens({ total: 0, fresh_input: 0, cache_read: 0, cache_write: 0, output: 0, cache_hit: null, calls: 0 }));
        const r = render(() => <DrawerTokens card={none} detail={detail()} />);
        expect(r.container.querySelector(".kanban-tokens__tabs")).toBeNull();
    });
});
