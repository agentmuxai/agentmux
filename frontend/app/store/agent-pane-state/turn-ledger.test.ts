// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// SPEC_AGENT_TURN_MODEL_AND_LIVE_STATUS_2026_10_08.md §4.4: the pane's reading
// of srv's turn ledger.

import { describe, expect, it } from "vitest";
import { update } from "./reducer";
import { initialState } from "./types";
import {
    isNewerLedger,
    parseTurnLedger,
    turnEndedAt,
    turnLiveOutput,
    turnOpen,
    turnSettling,
    turnToJoin,
    type TurnLedger,
} from "./turn-ledger";

const ledger = (over: Partial<TurnLedger> = {}): TurnLedger => ({
    turnId: 1_000,
    seq: 1,
    origin: "user",
    trigger: { kind: "user", from: null, external: false },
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

describe("parseTurnLedger", () => {
    it("reads srv's agentturn payload", () => {
        const l = parseTurnLedger({
            block_id: "b",
            turn_id: 1_791_400_000_000,
            origin: "automated",
            started_at_ms: 1_791_400_000_000,
            passes: 2,
            active: false,
            inputs: 1,
            counted_passes: 2,
            output_tokens: 4_200,
            cost_usd: 0.41,
            steps: 9,
            duration_api_ms: 60_000,
            last_pass_ended_at_ms: 1_791_400_090_000,
            settle_until_ms: 1_791_400_092_000,
        });
        expect(l).toMatchObject({
            origin: "automated",
            passes: 2,
            active: false,
            countedPasses: 2,
            outputTokens: 4_200,
            settleUntilMs: 1_791_400_092_000,
            endedAtMs: null,
            end: null,
        });
    });

    it("reads each end srv names, and none for one it doesn't know", () => {
        const wire = { turn_id: 1, started_at_ms: 1, active: false, ended_at_ms: 2 };
        expect(parseTurnLedger({ ...wire, end: "completed" })?.end).toBe("completed");
        expect(parseTurnLedger({ ...wire, end: "exited" })?.end).toBe("exited");
        expect(parseTurnLedger({ ...wire, end: "cancelled" })?.end).toBe("cancelled");
        expect(parseTurnLedger({ ...wire, end: "something-new" })?.end).toBeNull();
    });

    it("rejects anything that isn't one", () => {
        expect(parseTurnLedger(null)).toBeNull();
        expect(parseTurnLedger({ turn_id: 1 })).toBeNull();
        expect(parseTurnLedger({ turn_id: 1, started_at_ms: 1, active: "yes" })).toBeNull();
    });

    it("leaves an unknown origin unknown", () => {
        expect(parseTurnLedger({ turn_id: 1, started_at_ms: 1, active: true, origin: "cron" })?.origin).toBeNull();
    });
});

describe("turn state over time", () => {
    const settling = ledger({ active: false, lastPassEndedAtMs: 5_000, settleUntilMs: 7_000 });

    it("a running pass is an open turn", () => {
        expect(turnOpen(ledger(), 9_999_999)).toBe(true);
        expect(turnSettling(ledger(), 0)).toBe(false);
    });

    it("between passes, the turn is open until its settle window lapses", () => {
        expect(turnSettling(settling, 6_000)).toBe(true);
        expect(turnOpen(settling, 7_000)).toBe(true);
        expect(turnOpen(settling, 7_001)).toBe(false);
    });

    it("a lapsed turn ended at its last pass; an ended one at its end", () => {
        expect(turnEndedAt(settling, 6_000)).toBeNull();
        expect(turnEndedAt(settling, 8_000)).toBe(5_000);
        expect(turnEndedAt(ledger({ active: false, endedAtMs: 4_000, end: "completed" }), 0)).toBe(4_000);
    });
});

describe("turnLiveOutput", () => {
    const tokens = (output: number, stamp?: { turnId: number; pass: number }) => ({
        input: 1_000,
        output,
        ...(stamp ? { ledgerTurnId: stamp.turnId, ledgerPass: stamp.pass } : {}),
    });

    it("without a ledger, is the pass's own count (as before)", () => {
        expect(turnLiveOutput(null, tokens(300), 0)).toBe(300);
        expect(turnLiveOutput(null, null, 0)).toBeUndefined();
    });

    it("in a turn's first pass, is that pass's count", () => {
        expect(turnLiveOutput(ledger(), tokens(300, { turnId: 1_000, pass: 1 }), 0)).toBe(300);
    });

    it("adds the running pass to the passes srv has counted", () => {
        const l = ledger({ passes: 2, countedPasses: 1, outputTokens: 2_000 });
        expect(turnLiveOutput(l, tokens(300, { turnId: 1_000, pass: 2 }), 0)).toBe(2_300);
    });

    it("never counts a pass twice: tokens srv has already counted are left out", () => {
        // srv counted pass 1 (its result) before the pane cleared its tokens.
        const l = ledger({ active: false, countedPasses: 1, outputTokens: 2_000, settleUntilMs: 10_000 });
        expect(turnLiveOutput(l, tokens(1_900, { turnId: 1_000, pass: 1 }), 0)).toBe(2_000);
    });

    it("ignores tokens from another turn", () => {
        const l = ledger({ turnId: 2_000, passes: 2, countedPasses: 1, outputTokens: 500 });
        expect(turnLiveOutput(l, tokens(1_900, { turnId: 1_000, pass: 2 }), 0)).toBe(500);
    });

    it("after the turn ended, is the pass's own count again", () => {
        const l = ledger({ active: false, countedPasses: 2, outputTokens: 4_000, endedAtMs: 10, end: "completed" });
        expect(turnLiveOutput(l, tokens(50), 100)).toBe(50);
    });
});

describe("reducer: TurnObserved and the pass stamp", () => {
    it("stores the ledger, and ignores an older turn's arriving late", () => {
        let s = initialState("a");
        s = update(s, { type: "TurnObserved", ledger: ledger({ turnId: 2_000 }) }).state;
        s = update(s, { type: "TurnObserved", ledger: ledger({ turnId: 1_000 }) }).state;
        expect(s.turnLedger?.turnId).toBe(2_000);
        s = update(s, { type: "TurnObserved", ledger: ledger({ turnId: 2_000, passes: 2 }) }).state;
        expect(s.turnLedger?.passes).toBe(2);
    });

    it("stamps a call's tokens with the turn and pass it began in, through the call", () => {
        let s = initialState("a");
        s = update(s, { type: "TurnObserved", ledger: ledger({ turnId: 3_000, passes: 2 }) }).state;
        s = update(s, { type: "TokensIn", input: 900 }).state;
        expect(s.turnTokens).toMatchObject({ ledgerTurnId: 3_000, ledgerPass: 2 });
        s = update(s, { type: "TokensOut", output: 120 }).state;
        expect(s.turnTokens).toMatchObject({ ledgerTurnId: 3_000, ledgerPass: 2, output: 120 });
    });

    it("leaves tokens unstamped when srv has reported no turn", () => {
        const s = update(initialState("a"), { type: "TokensIn", input: 900 }).state;
        expect(s.turnTokens?.ledgerTurnId).toBeUndefined();
    });
});

describe("turnToJoin", () => {
    it("asks to join the latest turn, open or ended: srv decides whether it still may", () => {
        expect(turnToJoin(ledger())).toBe(1_000);
        expect(turnToJoin(ledger({ active: false, lastPassEndedAtMs: 5_000, endedAtMs: 5_000, end: "completed" }))).toBe(1_000);
        expect(turnToJoin(null)).toBeUndefined();
    });
});

describe("isNewerLedger", () => {
    it("takes a later turn, or a later state of the same turn, never an older one landing late", () => {
        const cur = ledger({ turnId: 5, seq: 10 });
        expect(isNewerLedger(ledger({ turnId: 5, seq: 11 }), cur)).toBe(true);
        expect(isNewerLedger(ledger({ turnId: 5, seq: 9 }), cur)).toBe(false);
        expect(isNewerLedger(ledger({ turnId: 6, seq: 2 }), cur)).toBe(true);
        expect(isNewerLedger(ledger({ turnId: 4, seq: 99 }), cur)).toBe(false);
        expect(isNewerLedger(cur, null)).toBe(true);
    });

    it("the reducer drops an older state of the same turn", () => {
        let s = initialState("a");
        s = update(s, { type: "TurnObserved", ledger: ledger({ seq: 5, active: true }) }).state;
        s = update(s, { type: "TurnObserved", ledger: ledger({ seq: 4, active: false }) }).state;
        expect(s.turnLedger?.active).toBe(true);
    });
});

describe("reducer: a turn srv starts after one that failed or was stopped", () => {
    const ended = (outcome: "errored" | "stopped" | "interrupted") => ({
        ...initialState("a"),
        turnLedger: ledger({ turnId: 10, seq: 3, active: true }),
        turnPhase: { kind: "Done" as const, outcome, finishedAt: 2_000 },
    });

    it.each(["errored", "stopped", "interrupted"] as const)("is shown running after a turn that ended as %s", (outcome) => {
        const r = update(ended(outcome), { type: "TurnObserved", ledger: ledger({ turnId: 11, seq: 4 }) }, 5_000);
        expect(r.state.turnPhase).toMatchObject({ kind: "Streaming", lastEventMs: 5_000 });
        expect(r.events).toEqual([{ type: "turn-active-reconciled" }]);
    });

    it("does not bring the failed turn itself back", () => {
        const later = update(ended("errored"), { type: "TurnObserved", ledger: ledger({ turnId: 10, seq: 4 }) }, 5_000).state;
        expect(later.turnPhase).toMatchObject({ kind: "Done", outcome: "errored" });
    });

    it("revives Done.errored when the same turn starts a follow-up pass", () => {
        const r = update(ended("errored"), { type: "TurnObserved", ledger: ledger({ turnId: 10, seq: 4, passes: 2, active: true }) }, 5_000);
        expect(r.state.turnPhase).toMatchObject({ kind: "Streaming", lastEventMs: 5_000 });
        expect(r.events).toEqual([{ type: "turn-active-reconciled" }]);
    });

    it.each(["stopped", "interrupted"] as const)("does not revive a %s turn on a higher pass count of the same turn", (outcome) => {
        const r = update(ended(outcome), { type: "TurnObserved", ledger: ledger({ turnId: 10, seq: 4, passes: 2, active: true }) }, 5_000);
        expect(r.state.turnPhase).toMatchObject({ kind: "Done", outcome });
        expect(r.events).toEqual([]);
    });

    it("does not revive Done.errored when the follow-up pass is already over", () => {
        const l = ledger({ turnId: 10, seq: 4, passes: 2, active: false, endedAtMs: 4_000, end: "completed" });
        expect(update(ended("errored"), { type: "TurnObserved", ledger: l }, 5_000).state.turnPhase).toMatchObject({
            kind: "Done",
            outcome: "errored",
        });
    });

    it("does not show a newer turn that is over already as running", () => {
        const l = ledger({ turnId: 11, seq: 4, active: false, endedAtMs: 4_000, end: "completed" });
        expect(update(ended("errored"), { type: "TurnObserved", ledger: l }, 5_000).state.turnPhase.kind).toBe("Done");
    });
});

describe("reducer: the pane's own carry of each pass's figures", () => {
    const end = (s: ReturnType<typeof initialState>, output: number) =>
        update(s, { type: "TurnEnd", stats: { output_tokens: output, cost_usd: 0.1, num_turns: 2 } }).state;

    it("sums the passes of the turn srv reported, and starts over for the next turn", () => {
        let s = initialState("a");
        s = update(s, { type: "TurnObserved", ledger: ledger({ turnId: 10, seq: 1 }) }).state;
        s = end(s, 100);
        s = end(s, 50);
        expect(s.turnCarry).toMatchObject({ turnId: 10, passes: 2, outputTokens: 150, steps: 4 });
        expect(s.turnCarry?.costUsd).toBeCloseTo(0.2);
        s = update(s, { type: "TurnObserved", ledger: ledger({ turnId: 11, seq: 2 }) }).state;
        s = end(s, 7);
        expect(s.turnCarry).toMatchObject({ turnId: 11, passes: 1, outputTokens: 7 });
    });

    it("carries nothing without a ledger", () => {
        expect(end(initialState("a"), 100).turnCarry).toBeNull();
    });
});

describe("reducer: a pass's end that arrives after srv started the next one", () => {
    type State = ReturnType<typeof initialState>;
    const observed = (s: State, over: Partial<TurnLedger>) => update(s, { type: "TurnObserved", ledger: ledger(over) }).state;
    const init = (s: State) => update(s, { type: "StreamSessionStarted" }).state;
    const end = (s: State) => update(s, { type: "TurnEnd", stats: { output_tokens: 5 } }).state;
    /** A pass runs, and the stream has reached its `init`. */
    const running = (): State => {
        const streaming = { kind: "Streaming" as const, bufferSize: 0, toolsActive: 0, lastEventMs: 1_000 };
        return init(observed({ ...initialState("a"), turnPhase: streaming }, { seq: 1 }));
    };

    it.each([
        ["the same turn's next pass", { seq: 2, passes: 2 }],
        ["a new turn", { seq: 1, turnId: 2_000 }],
    ])("leaves the pane working through %s", (_name, next) => {
        const s = end(observed(running(), next));
        expect(s.turnPhase.kind).toBe("Streaming");
        expect(s.sessionStats).toMatchObject({ output_tokens: 5 });
    });

    it("settles at that next pass's own end", () => {
        let s = end(observed(running(), { seq: 2, passes: 2 }));
        s = observed(init(s), { seq: 3, passes: 2, active: false });
        expect(end(s).turnPhase).toMatchObject({ kind: "Done", outcome: "completed" });
    });

    it("settles at the end of the pass srv still runs, as before", () => {
        expect(end(running()).turnPhase).toMatchObject({ kind: "Done", outcome: "completed" });
    });
});
