// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Claude's result line carries the whole session's total, so the pane cannot add it per turn: the session's cost
// is what srv's turn ledger says each turn rose by.

import { describe, expect, it } from "vitest";
import { onTurnObserved } from "./reducer-turn";
import { costRise, type TurnLedger } from "./turn-ledger";
import { initialState, type AgentPaneState } from "./types";

const ledger = (over: Partial<TurnLedger> = {}): TurnLedger => ({
    turnId: 1_000,
    seq: 1,
    origin: "user",
    trigger: null,
    absorbed: [],
    startedAtMs: 1_000,
    passes: 1,
    active: true,
    inputs: 0,
    countedPasses: 0,
    outputTokens: 0,
    costUsd: 0,
    steps: 0,
    durationApiMs: 0,
    lastPassEndedAtMs: null,
    settleUntilMs: null,
    endedAtMs: null,
    end: null,
    ...over,
});

const observe = (state: AgentPaneState, l: TurnLedger) => onTurnObserved(state, { type: "TurnObserved", ledger: l }, 2_000).state;

describe("what a turn's report adds to the session's cost", () => {
    it("is the rise within a turn, and all of a later turn", () => {
        expect(costRise(ledger({ costUsd: 0.25 }), ledger({ seq: 2, costUsd: 0.75 }))).toBeCloseTo(0.5);
        expect(costRise(ledger({ costUsd: 0.75 }), ledger({ turnId: 2_000, costUsd: 0.1 }))).toBeCloseTo(0.1);
    });

    it("is nothing for a finished turn first seen now: it was spent before", () => {
        expect(costRise(undefined, ledger({ active: false, costUsd: 3 }))).toBe(0);
        expect(costRise(null, ledger({ active: true, costUsd: 0.4 }))).toBeCloseTo(0.4);
    });
});

describe("the pane's session cost", () => {
    it("adds each turn once, however often srv reports it", () => {
        let state = observe(initialState("a"), ledger());
        state = observe(state, ledger({ seq: 2, countedPasses: 1, costUsd: 0.25 }));
        state = observe(state, ledger({ seq: 3, countedPasses: 1, costUsd: 0.25, active: false }));
        state = observe(state, ledger({ turnId: 2_000, seq: 4 }));
        state = observe(state, ledger({ turnId: 2_000, seq: 5, countedPasses: 1, costUsd: 0.5 }));
        expect(state.sessionTotals?.cost_usd).toBeCloseTo(0.75);
    });

    it("keeps the other totals", () => {
        const start = { ...initialState("a"), sessionTotals: { input_tokens: 10, num_turns: 1 } };
        const state = observe(observe(start, ledger()), ledger({ seq: 2, costUsd: 0.2 }));
        expect(state.sessionTotals).toEqual({ input_tokens: 10, num_turns: 1, cost_usd: 0.2 });
    });

    it("leaves the totals alone when nothing was spent", () => {
        const start = initialState("a");
        expect(observe(start, ledger()).sessionTotals).toBe(start.sessionTotals);
    });
});
