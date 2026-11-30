// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A card's token line: the counts srv sent, in words, with every gap named and nothing priced.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";

import { DrawerTokens, tokenLine } from "./kanban-tokens";
import type { KanbanCardFields, KanbanCardTokens } from "./kanban-types";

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

    it("never shows a money figure", () => {
        const { container } = render(() => <DrawerTokens card={card(tokens({ not_measured: ["Gemma"], outside_review_rounds: 2 }))} />);
        expect(container.textContent).not.toMatch(/[$€£]|usd|dollar|price/i);
    });
});
