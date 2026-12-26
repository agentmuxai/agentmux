// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * useAgentFailure auto-retry budget (§6). Pins the invariants reagent
 * flagged on #1485 and #1987:
 *   1. a sustained transient failure auto-retries at most once per rung of
 *      `AUTO_RETRY_BACKOFF_S`, then caps (no infinite hammer). The ladder
 *      widened from [5, 10] to [5, 15, 30, 60, 120] — ~15s of coverage was
 *      shorter than a typical 429/529 episode — so these tests derive their
 *      expectations from `LADDER_MS` rather than hardcoding the count;
 *   2. the budget is restored after a genuine turn success (`turn-ended`
 *      with outcome "completed" — the reducer's own authoritative verdict,
 *      not an inference from raw process-exit timing), so a later
 *      unrelated transient gets the full ladder again (#1485);
 *   3. the budget is ALSO restored when the user composes and sends a
 *      genuinely fresh message while the failure row is still showing,
 *      bypassing Retry (simulated here as an external `state.failure`
 *      clear the hook did not itself initiate) — reagent P1 on #1987
 *      found the previous ControllerStatus-based check for this was dead
 *      code in practice (TurnStart clears `state.failure` synchronously,
 *      long before the backend's async event this hook used to wait for
 *      could ever round-trip), which meant persistent-mode agents — the
 *      exact case #1987 targets — could NEVER get their budget reset by
 *      this path.
 */

import { createMemo, createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PaneFailure } from "@/app/store/agent-pane-state/types";
import type { AgentPaneEvent } from "@/app/store/agent-pane-state-store";
import { __resetListeners, fireEvent } from "@/app/store/agent-pane-state-store";
import { recycleBlockers } from "@/app/store/recycle-blockers";
import { forgetRefusedSend, refusedSendOf, rememberRefusedSend } from "../failure/refused-send";
import { raiseFailure } from "../failure/failure-writer";
import { refusedMessageFailure } from "../failure/refused-message";

const hub = vi.hoisted(() => ({
    handlers: new Map<string, (e: unknown) => void>(),
    persistedFailure: null as AgentFailure | null,
}));

vi.mock("@/app/store/mps", () => {
    const mock = {
        muxEventSubscribe: vi.fn((sub: { eventType: string; handler: (e: unknown) => void }) => {
            hub.handlers.set(sub.eventType, sub.handler);
            return () => hub.handlers.delete(sub.eventType);
        }),
    };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        mock.muxEventSubscribe({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); } } as any);
    return { ...mock, onMuxEvent };
});
vi.mock("@/app/store/mos", () => ({ makeORef: (a: string, b: string) => `${a}:${b}` }));
vi.mock("@/app/store/global", () => ({
    getBlockMetaKeyAtom: (_blockId: string, _key: string) => () => hub.persistedFailure,
}));
const restoreRefusedSendMock = vi.hoisted(() => vi.fn());
vi.mock("../failure/refused-send-restore", () => ({ restoreRefusedSend: restoreRefusedSendMock }));
const setBlockMetaMock = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: setBlockMetaMock }));
const writeTextMock = vi.fn();
vi.mock("@/util/clipboard", () => ({ writeText: (text: string) => writeTextMock(text) }));

import {
    COMPLETION_GRACE_MS,
    jitteredBackoffSeconds,
    quotaLine,
    RESEND_AFTER_RESET_MS,
    RESEND_JITTER_MS,
    SEED_WAIT_MS,
    TAKEOVER_CONFIRM_MS,
    useAgentFailure,
    type UseAgentFailureResult,
} from "./useAgentFailure";
import type { AccountState } from "../failure/failure-verdict";
import type { AgentFailure } from "@/types/rpc/AgentFailure";

const BLOCK_ID = "b";
const transient = (): AgentFailure => ({ code: "rate_limited", title: "Throttled", detail: "429", retryable: true });

const fire = (type: string, data: unknown) => {
    const h = hub.handlers.get(type);
    if (!h) throw new Error(`no "${type}" handler registered — useAgentFailure onMount did not run`);
    h({ data });
};
const failingTurn = () => fire("agentfailure", transient());
// The reducer's own authoritative "this turn genuinely succeeded" verdict
// (real agent-pane-state-store multicast, matching production wiring —
// see `unsubTurnEnded` in useAgentFailure.ts). A failed turn goes through
// FailureObserved instead and never emits this, so it can't misfire here.
const turnEnded = () =>
    fireEvent(BLOCK_ID, { type: "turn-ended", outcome: "completed", statsMerged: false, stoppingCleared: false });
// A turn-ended counts as a success once COMPLETION_GRACE_MS has passed with no failure beside it.
const successfulTurnEnded = () => {
    turnEnded();
    vi.advanceTimersByTime(COMPLETION_GRACE_MS);
};
const hasRetryCountdown = (ui: UseAgentFailureResult) =>
    (ui.row()?.actions ?? []).some((a) => a.label === "Retry now (5s)");

// Minimal fake AgentPaneModel: dispatchPane mirrors ONLY the two commands
// this hook actually sends (FailureObserved / FailureCleared) against a
// local signal — a faithful stand-in for the real reducer's `state.failure`
// field for the purposes of this hook-level test (no TurnStart/turnPhase
// involved here; that's covered by agent-pane-state/reducer.panels.test.ts).
const makeFakeModel = () => {
    const [failure, setFailure] = createSignal<PaneFailure | null>(null);
    const model = {
        blockId: BLOCK_ID,
        disposed: false,
        dispatchPane: vi.fn((command: { type: string; failure?: AgentFailure; at?: number }) => {
            if (command.type === "FailureObserved") {
                setFailure({ data: command.failure!, at: command.at! });
            } else if (command.type === "FailureCleared") {
                setFailure(null);
            }
            return [];
        }),
        dispatchDoc: vi.fn(() => []),
    };
    return { model: model as any, failure };
};

/** Simulates the reducer's TurnStart implicitly clearing a pre-existing
 *  `state.failure` — i.e. a fresh message sent OUTSIDE this hook's own
 *  `doRetry`, bypassing Retry entirely. Calling `model.dispatchPane`
 *  directly (rather than through the hook's `row().actions` Retry button)
 *  is exactly what makes this "external" from the hook's point of view. */
const simulateFreshTurnStartClearingFailure = (model: { dispatchPane: (c: unknown) => AgentPaneEvent[] }) =>
    model.dispatchPane({ type: "FailureCleared" });

const mkUI = (onRetry: () => void, reconnect?: Parameters<typeof useAgentFailure>[0]["reconnect"]) => {
    const { model, failure } = makeFakeModel();
    const ui = useAgentFailure({
        blockId: BLOCK_ID,
        model,
        failure,
        onRetry,
        onLoginAgain() {},
        onLoginViaTerminal() {},
        onOpenAccounts() {},
        onNewSession() {},
        reconnect,
    });
    return { ui, model };
};

describe("useAgentFailure P1.2 — persisted meta seed on mount", () => {
    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        vi.useFakeTimers();
    });
    afterEach(() => vi.useRealTimers());

    it("seeds failure row from block meta agent:last_failure on mount", async () => {
        const authFailure: AgentFailure = {
            code: "auth",
            title: "Not authenticated",
            detail: "401 Invalid authentication credentials",
            retryable: false,
        };
        hub.persistedFailure = authFailure;
        await createRoot(async (dispose) => {
            const { ui } = mkUI(vi.fn());
            await Promise.resolve(); // flush onMount
            expect(ui.row()).not.toBeNull();
            expect(ui.row()!.title).toBe("Not authenticated");
            dispose();
        });
    });

    it("shows no failure row when agent:last_failure meta is null", async () => {
        hub.persistedFailure = null;
        await createRoot(async (dispose) => {
            const { ui } = mkUI(vi.fn());
            await Promise.resolve();
            expect(ui.row()).toBeNull();
            dispose();
        });
    });
});

/** The production ladder, in ms. Kept here so a change to the backoff policy
 *  updates every budget test from one place. Jitter is pinned to its midpoint
 *  in `beforeEach`, so these land on their nominal values. */
const LADDER_MS = [5000, 15000, 30000, 60000, 120000];

/** Drive a sustained transient failure through every rung, exhausting the
 *  auto-retry budget. Leaves the hook capped (manual-retry only). */
function burnBudgetToCap(failingTurn: () => void): number {
    for (const delay of LADDER_MS) {
        failingTurn();
        vi.advanceTimersByTime(delay);
    }
    return LADDER_MS.length;
}

describe("useAgentFailure auto-retry budget (§6)", () => {
    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        __resetListeners();
        vi.useFakeTimers();
        // Pin jitter to its midpoint (factor exactly 1.0) so the ladder below
        // lands on its nominal seconds. Jitter itself is covered separately.
        vi.spyOn(Math, "random").mockReturnValue(0.5);
    });
    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("auto-retries a sustained transient failure across the full ladder, then caps", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve(); // flush onMount subscriptions

            // [5, 15, 30, 60, 120] — exponential, bounded. Covers ~4 minutes,
            // which spans a typical 429/529 episode; the old [5, 10] ladder
            // gave up after ~15s while the failure was still retryable.
            const ladderMs = [5000, 15000, 30000, 60000, 120000];

            failingTurn(); // failure 1 → arm the first rung
            expect(hasRetryCountdown(ui)).toBe(true);
            vi.advanceTimersByTime(ladderMs[0]);
            expect(onRetry).toHaveBeenCalledTimes(1);

            for (let i = 1; i < ladderMs.length; i++) {
                failingTurn();
                // Each rung must fire only at its own (longer) delay: prove the
                // ladder actually grew rather than staying at the old 10s.
                vi.advanceTimersByTime(ladderMs[i] - 1000);
                expect(onRetry).toHaveBeenCalledTimes(i);
                vi.advanceTimersByTime(1000);
                expect(onRetry).toHaveBeenCalledTimes(i + 1);
            }

            failingTurn(); // one past the ladder → capped
            vi.advanceTimersByTime(600000);
            expect(onRetry).toHaveBeenCalledTimes(ladderMs.length); // cap holds
            // Manual retry still offered, as the lapsed note (no countdown, no error colour).
            expect(ui.verdict()).toBe("lapsed");
            expect((ui.row()?.actions ?? []).some((a) => a.label === "Retry")).toBe(true);

            dispose();
        });
    });

    it("moves the lapsed note's age on as time passes", async () => {
        await createRoot(async (dispose) => {
            const { ui } = mkUI(vi.fn());
            // As the pane reads it: `row()` computes on every call, so only a memo shows whether it redraws.
            const title = createMemo(() => ui.row()?.title);
            await Promise.resolve(); // flush onMount subscriptions

            burnBudgetToCap(failingTurn);
            failingTurn(); // one past the ladder → the note that only offers Retry
            expect(title()).toContain("just now");

            vi.advanceTimersByTime(5 * 60_000);
            expect(title()).toContain("5 min ago");

            dispose();
        });
    });

    it("jitters each rung within ±20% and never counts down from zero", () => {
        // Fleet broadcasts / cron sweeps can fail many agents on the same
        // instant; without jitter they all retry on the identical second and
        // can re-trigger the 529 they're backing off from.
        expect(jitteredBackoffSeconds(60, () => 0.5)).toBe(60); // midpoint → no change
        expect(jitteredBackoffSeconds(60, () => 0)).toBe(48); // -20%
        expect(jitteredBackoffSeconds(60, () => 1)).toBe(72); // +20%

        // Floor: a small rung must never produce a 0s countdown.
        expect(jitteredBackoffSeconds(1, () => 0)).toBeGreaterThanOrEqual(1);

        // Every rung stays inside the band for any rand() in [0, 1).
        for (const base of [5, 15, 30, 60, 120]) {
            for (const r of [0, 0.25, 0.5, 0.75, 0.99]) {
                const s = jitteredBackoffSeconds(base, () => r);
                expect(s).toBeGreaterThanOrEqual(Math.round(base * 0.8));
                expect(s).toBeLessThanOrEqual(Math.round(base * 1.2));
            }
        }
    });

    it("a sustained run of failures does NOT reset the cap", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            mkUI(onRetry);
            await Promise.resolve();

            const cap = burnBudgetToCap(failingTurn);
            failingTurn();
            vi.advanceTimersByTime(600000);
            expect(onRetry).toHaveBeenCalledTimes(cap); // repeated failures never reset the budget

            dispose();
        });
    });

    it("restores the full budget after a genuine turn success (turn-ended outcome completed)", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve();

            // Burn the budget to the cap.
            const cap = burnBudgetToCap(failingTurn);
            expect(onRetry).toHaveBeenCalledTimes(cap);

            // The retried turn genuinely succeeds — the reducer's own
            // authoritative verdict, not an inference from process-exit timing.
            successfulTurnEnded();

            // A fresh transient failure now auto-retries again on a full budget.
            fire("agentfailure", transient());
            expect(hasRetryCountdown(ui)).toBe(true); // back at the first rung
            vi.advanceTimersByTime(LADDER_MS[0]);
            expect(onRetry).toHaveBeenCalledTimes(cap + 1);

            dispose();
        });
    });

    it("restores the full budget when a fresh message is sent while the failure row is still showing (reagent P1 on #1987)", async () => {
        // Regression guard for reagent's finding that the previous
        // ControllerStatus-based check for this case was dead code in
        // practice — TurnStart clears state.failure synchronously, well
        // before the backend's async ControllerStatus:running event the old
        // check waited for could ever land. Persistent-mode agents (this
        // PR's whole target) never even emit that event between turns, so
        // the budget could never reset for them via that path. This test
        // exercises the replacement: the state.failure transition-effect,
        // triggered here by dispatching FailureCleared directly against the
        // model (bypassing the hook's own Retry button entirely) — exactly
        // what a fresh, unrelated TurnStart looks like from the hook's
        // point of view.
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui, model } = mkUI(onRetry);
            await Promise.resolve();

            // Burn the budget to the cap.
            const cap = burnBudgetToCap(failingTurn);
            expect(onRetry).toHaveBeenCalledTimes(cap);

            failingTurn(); // failure 3 → would be capped on the old budget
            expect(hasRetryCountdown(ui)).toBe(false);

            // A fresh message clears the row from OUTSIDE this hook (not via
            // doRetry) — simulates TurnStart's implicit clear.
            simulateFreshTurnStartClearingFailure(model);

            // A new transient failure now auto-retries again on a full budget.
            fire("agentfailure", transient());
            expect(hasRetryCountdown(ui)).toBe(true); // back at the first rung
            vi.advanceTimersByTime(LADDER_MS[0]);
            expect(onRetry).toHaveBeenCalledTimes(cap + 1);

            dispose();
        });
    });

    it("drops the countdown when a fresh message takes the row away, so that message is not sent again", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { model } = mkUI(onRetry);
            await Promise.resolve();

            failingTurn(); // the countdown is running
            simulateFreshTurnStartClearingFailure(model);
            vi.advanceTimersByTime(600000);
            expect(onRetry).not.toHaveBeenCalled();

            dispose();
        });
    });

    it("does NOT reset the budget when Retry itself clears the row (same episode)", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            mkUI(onRetry);
            await Promise.resolve();

            failingTurn(); // failure 1 → arm 5s, autoRetries becomes 1
            vi.advanceTimersByTime(5000); // auto-retry 1 fires -> doRetry() clears via `clear()`
            expect(onRetry).toHaveBeenCalledTimes(1);

            failingTurn(); // failure 2 → must arm the SECOND rung (15s), not reset to the first (5s)
            expect(onRetry).toHaveBeenCalledTimes(1);
            vi.advanceTimersByTime(5000); // if the budget had wrongly reset, this would already fire
            expect(onRetry).toHaveBeenCalledTimes(1);
            vi.advanceTimersByTime(LADDER_MS[1] - 5000); // completes the real second rung
            expect(onRetry).toHaveBeenCalledTimes(2);

            dispose();
        });
    });
});

// The countdown runs to a fixed deadline, whether or not the pane is visible
// (REPORT_TIMERS_DEADLINES_AND_CLOCKS_AUDIT_2026_10_17 §4.2).
describe("useAgentFailure — a failed turn ends too, and that is not a success (#48173)", () => {
    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        __resetListeners();
        vi.useFakeTimers();
        vi.spyOn(Math, "random").mockReturnValue(0.5);
    });
    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("the ladder grows when each failed attempt also ends its turn, whichever event comes first", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve();

            failingTurn();
            turnEnded(); // the failure first, then the turn's end
            vi.advanceTimersByTime(COMPLETION_GRACE_MS);
            vi.advanceTimersByTime(LADDER_MS[0] - COMPLETION_GRACE_MS);
            expect(onRetry).toHaveBeenCalledTimes(1);

            turnEnded(); // the turn's end first, then its failure
            vi.advanceTimersByTime(500);
            failingTurn();
            vi.advanceTimersByTime(COMPLETION_GRACE_MS);
            expect(ui.row()).not.toBeNull(); // a failure beside the end does not heal the row
            vi.advanceTimersByTime(LADDER_MS[1] - 1000 - COMPLETION_GRACE_MS);
            expect(onRetry).toHaveBeenCalledTimes(1); // 15 s, not the first rung's 5 s again
            vi.advanceTimersByTime(1000 + COMPLETION_GRACE_MS);
            expect(onRetry).toHaveBeenCalledTimes(2);

            // Attempts three to five, each one's turn ending beside its failure: it never starts over.
            for (let i = 2; i < LADDER_MS.length; i++) {
                failingTurn();
                turnEnded();
                vi.advanceTimersByTime(LADDER_MS[i] - 1000);
                expect(onRetry).toHaveBeenCalledTimes(i);
                vi.advanceTimersByTime(1000);
                expect(onRetry).toHaveBeenCalledTimes(i + 1);
            }
            failingTurn();
            turnEnded();
            vi.advanceTimersByTime(600000);
            expect(onRetry).toHaveBeenCalledTimes(LADDER_MS.length); // spent: manual from here
            expect(ui.verdict()).toBe("lapsed");

            dispose();
        });
    });

    it("the row says it in its title, which wraps in a narrow pane: tried 3 times, next in 30 s", async () => {
        await createRoot(async (dispose) => {
            const { ui } = mkUI(() => {});
            await Promise.resolve();
            failingTurn();
            vi.advanceTimersByTime(LADDER_MS[0]);
            failingTurn();
            vi.advanceTimersByTime(LADDER_MS[1]);
            failingTurn();
            expect(ui.row()?.title).toBe("Throttled, tried 3 times, next in 30 s");
            expect(ui.row()?.meta).toBe("rate_limited · retryable");
            dispose();
        });
    });
});

describe("useAgentFailure — a message that was not sent is not healed by a turn completing", () => {
    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        __resetListeners();
        vi.useFakeTimers();
    });
    afterEach(() => vi.useRealTimers());

    // A held message is sent as its turn ends, or at a tool boundary inside it: the turn completes around the refusal.
    it.each([
        ["after its turn ended", true],
        ["before its turn ended", false],
    ])("keeps the row of a message refused %s", async (_when, endedFirst) => {
        await createRoot(async (dispose) => {
            const { ui, model } = mkUI(vi.fn());
            await Promise.resolve();
            if (endedFirst) turnEnded();
            vi.advanceTimersByTime(1000);
            raiseFailure(model, { source: "command", failure: refusedMessageFailure("no controller for block 1"), at: Date.now(), endsTurn: false });
            vi.advanceTimersByTime(1000);
            if (!endedFirst) turnEnded();
            vi.advanceTimersByTime(COMPLETION_GRACE_MS * 2);
            expect(ui.row()?.title).toContain("Not sent.");
            dispose();
        });
    });

    // Dismissing "Not sent" says nothing about an earlier turn that failed on the network and waits to be offered.
    it("leaves the reconnect recovery alone when its row is dismissed", async () => {
        await createRoot(async (dispose) => {
            const reconnect = { waitsForReconnect: () => false, reconnectHint: () => null, retry: () => false, retryBusy: () => false, failureDismissed: vi.fn() };
            const { ui, model } = mkUI(vi.fn(), reconnect);
            await Promise.resolve();
            raiseFailure(model, { source: "command", failure: refusedMessageFailure("no controller for block 1"), at: Date.now(), endsTurn: false });
            ui.row()!.actions.find((a) => a.close)!.onClick();
            expect(ui.row()).toBeNull();
            expect(reconnect.failureDismissed).not.toHaveBeenCalled();
            dispose();
        });
    });

    // With no answer the message may have arrived, and a turn completing is its answer.
    it("removes the row of a send that got no answer once a turn completes", async () => {
        await createRoot(async (dispose) => {
            const { ui, model } = mkUI(vi.fn());
            await Promise.resolve();
            raiseFailure(model, { source: "command", failure: refusedMessageFailure("EC-TIME: still running"), at: Date.now(), endsTurn: false });
            expect(ui.row()).not.toBeNull();
            vi.advanceTimersByTime(1000);
            successfulTurnEnded();
            expect(ui.row()).toBeNull();
            dispose();
        });
    });
});

describe("useAgentFailure — a usage limit waits for its reset (#48173)", () => {
    const limit = (resetsAtMs?: number): AgentFailure => ({
        code: "usage_limit",
        title: "Usage limit reached",
        detail: "",
        retryable: false,
        ...(resetsAtMs != null ? { resetsAtMs } : {}),
    });
    const NOW = Date.UTC(2026, 10, 20, 2, 0, 0);

    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        __resetListeners();
        vi.useFakeTimers();
        vi.setSystemTime(NOW);
        vi.spyOn(Math, "random").mockReturnValue(0);
    });
    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("sends nothing before the reset, then the waiting message once, and not again", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve();
            const reset = NOW + 70 * 60_000;
            fire("agentfailure", limit(reset));
            expect(ui.row()?.title).toMatch(/^Out of quota until .+, in 1 h$/);
            expect(hasRetryCountdown(ui)).toBe(false); // no timed retry for a quota

            vi.advanceTimersByTime(70 * 60_000 + RESEND_AFTER_RESET_MS - 1000);
            expect(onRetry).not.toHaveBeenCalled();
            vi.advanceTimersByTime(1000);
            expect(onRetry).toHaveBeenCalledTimes(1);
            vi.advanceTimersByTime(24 * 3600_000);
            expect(onRetry).toHaveBeenCalledTimes(1);

            dispose();
        });
    });

    it("the row counts the minutes down on its own, without anything else redrawing it", async () => {
        await createRoot(async (dispose) => {
            const { ui } = mkUI(() => {});
            await Promise.resolve();
            fire("agentfailure", limit(NOW + 24 * 60_000));
            expect(ui.row()?.title).toMatch(/, in 24 min$/);
            vi.advanceTimersByTime(60_000);
            expect(ui.row()?.title).toMatch(/, in 23 min$/);
            vi.advanceTimersByTime(3 * 60_000);
            expect(ui.row()?.title).toMatch(/, in 20 min$/);
            dispose();
        });
    });

    it("the jitter spreads panes on one account over RESEND_JITTER_MS after the reset", async () => {
        vi.spyOn(Math, "random").mockReturnValue(0.999);
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            mkUI(onRetry);
            await Promise.resolve();
            fire("agentfailure", limit(NOW + 60_000));
            vi.advanceTimersByTime(60_000 + RESEND_AFTER_RESET_MS + RESEND_JITTER_MS - 1000);
            expect(onRetry).not.toHaveBeenCalled();
            vi.advanceTimersByTime(1000);
            expect(onRetry).toHaveBeenCalledTimes(1);
            dispose();
        });
    });

    it("a replacement limit with a later reset moves the send to that reset, and sends once", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            mkUI(onRetry);
            await Promise.resolve();
            fire("agentfailure", limit(NOW + 60 * 60_000));
            vi.advanceTimersByTime(30 * 60_000);
            fire("agentfailure", limit(NOW + 3 * 3600_000));

            // The first reset passes with nothing sent: the limit now says later.
            vi.advanceTimersByTime(30 * 60_000 + RESEND_AFTER_RESET_MS + 1000);
            expect(onRetry).not.toHaveBeenCalled();
            vi.advanceTimersByTime(2 * 3600_000 + RESEND_AFTER_RESET_MS);
            expect(onRetry).toHaveBeenCalledTimes(1);
            vi.advanceTimersByTime(24 * 3600_000);
            expect(onRetry).toHaveBeenCalledTimes(1);
            dispose();
        });
    });

    it("a message the person sent meanwhile, or a dismiss, takes the place of the resend", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve();
            fire("agentfailure", limit(NOW + 60_000));
            fireEvent(BLOCK_ID, { type: "turn-started", at: NOW } as AgentPaneEvent);
            vi.advanceTimersByTime(3600_000);
            expect(onRetry).not.toHaveBeenCalled();

            fire("agentfailure", limit(NOW + 2 * 3600_000));
            ui.row()!.actions.find((a) => (a as { close?: boolean }).close)!.onClick!();
            vi.advanceTimersByTime(4 * 3600_000);
            expect(onRetry).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("a limit with no known reset shows its own title and waits for the person", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve();
            fire("agentfailure", limit());
            expect(ui.row()?.title).toBe("Usage limit reached");
            vi.advanceTimersByTime(24 * 3600_000);
            expect(onRetry).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("says the limit in plain words only for a usage limit whose reset is still ahead", () => {
        expect(quotaLine(limit(NOW + 24 * 60_000), NOW)).toMatch(/^Out of quota until .+, in 24 min$/);
        expect(quotaLine(limit(NOW - 1000), NOW)).toBeUndefined();
        expect(quotaLine(limit(), NOW)).toBeUndefined();
        expect(quotaLine({ ...transient(), resetsAtMs: NOW + 60_000 }, NOW)).toBeUndefined();
    });
});

describe("useAgentFailure auto-retry deadline", () => {
    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        __resetListeners();
        vi.useFakeTimers();
        vi.spyOn(Math, "random").mockReturnValue(0.5); // pin jitter to the nominal ladder values
    });
    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("fires on the first tick after its deadline, however late that tick runs", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            mkUI(onRetry);
            await Promise.resolve();

            failingTurn(); // arms the first 5s rung
            // A throttled background window: the clock moves on while the
            // interval doesn't run. Counting ticks, this would still be 4s away.
            vi.setSystemTime(Date.now() + 10_000);
            vi.advanceTimersByTime(1_000);
            expect(onRetry).toHaveBeenCalledTimes(1);

            dispose();
        });
    });

    it("still fires at the rung's delay when ticks run on time", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            mkUI(onRetry);
            await Promise.resolve();

            failingTurn();
            vi.advanceTimersByTime(4_000);
            expect(onRetry).not.toHaveBeenCalled();
            vi.advanceTimersByTime(1_000);
            expect(onRetry).toHaveBeenCalledTimes(1);

            dispose();
        });
    });

    it("an armed countdown blocks a renderer recycle until the retry fires", async () => {
        await createRoot(async (dispose) => {
            mkUI(vi.fn());
            await Promise.resolve();

            failingTurn();
            expect(recycleBlockers()).toContain("a failed turn is about to be retried");
            vi.advanceTimersByTime(5_000);
            expect(recycleBlockers()).not.toContain("a failed turn is about to be retried");

            dispose();
        });
    });
});

describe("useAgentFailure — turnAttempted forwarding (PLAN_LOGIN_CTA_SURFACE_CONSOLIDATION_2026_09_02)", () => {
    // The single most load-bearing invariant of the login-CTA consolidation.
    // One button now serves both the "never signed in" and "a turn got 401'd"
    // cases; it distinguishes them ONLY by forwarding the failure's own
    // `turnAttempted` into relogin()'s `retryAfterLogin`. Passing true for a
    // never-started agent makes a successful login silently re-send that
    // agent's last OLD message as a new turn — the exact bug the deleted blue
    // "Log in" bar's own call site was written to avoid.
    const authFailure: AgentFailure = {
        code: "auth", title: "Not authenticated", detail: "401", retryable: true,
    };

    const clickLoginAgain = (turnAttempted?: boolean) => {
        const seen: boolean[] = [];
        createRoot((dispose) => {
            const [failure] = createSignal<PaneFailure | null>({
                data: authFailure, at: 1, ...(turnAttempted === undefined ? {} : { turnAttempted }),
            });
            const ui = useAgentFailure({
                blockId: BLOCK_ID,
                model: { blockId: BLOCK_ID, disposed: false, dispatchPane: vi.fn(() => []), dispatchDoc: vi.fn(() => []) } as any,
                failure,
                onRetry() {},
                onLoginAgain: (t) => void seen.push(t),
                onLoginViaTerminal() {},
                onOpenAccounts() {},
                onNewSession() {},
            });
            ui.row()?.actions.find((a) => a.glyph === "🔑")?.onClick();
            dispose();
        });
        return seen;
    };

    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        __resetListeners();
    });

    it("forwards turnAttempted:false — the never-signed-in case must NOT retry a turn", () => {
        expect(clickLoginAgain(false)).toEqual([false]);
    });

    it("forwards turnAttempted:true — a real 401 SHOULD re-run the failed turn", () => {
        expect(clickLoginAgain(true)).toEqual([true]);
    });

    it("defaults to true when the failure predates the field", () => {
        expect(clickLoginAgain(undefined)).toEqual([true]);
    });

    it("the label and the forwarded flag always agree about which case this is", () => {
        // Guards the specific way this could rot: label says "Log in" (no turn
        // to retry) while the handler still asks to retry one, or vice versa.
        for (const turnAttempted of [true, false]) {
            const seen: boolean[] = [];
            createRoot((dispose) => {
                const [failure] = createSignal<PaneFailure | null>({ data: authFailure, at: 1, turnAttempted });
                const ui = useAgentFailure({
                    blockId: BLOCK_ID,
                    model: { blockId: BLOCK_ID, disposed: false, dispatchPane: vi.fn(() => []), dispatchDoc: vi.fn(() => []) } as any,
                    failure,
                    onRetry() {},
                    onLoginAgain: (t) => void seen.push(t),
                    onLoginViaTerminal() {},
                    onOpenAccounts() {},
                    onNewSession() {},
                });
                const action = ui.row()?.actions.find((a) => a.glyph === "🔑");
                action?.onClick();
                expect(action?.label).toBe(turnAttempted ? "Login Again" : "Log in");
                dispose();
            });
            expect(seen).toEqual([turnAttempted]);
        }
    });
});

// SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24 §4.6: Take over stops the agent
// in another AgentMux instance, so it takes two clicks, and a failed
// takeover keeps the row with the reason.
describe("useAgentFailure — Take over (live_elsewhere)", () => {
    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        vi.useFakeTimers();
    });
    afterEach(() => vi.useRealTimers());

    const liveElsewhere = (): AgentFailure => ({
        code: "live_elsewhere",
        title: "Running in another AgentMux instance",
        detail: "Agent3 is already running in another AgentMux instance on this host (channel x).",
        retryable: false,
    });

    const mount = (onTakeOver: (t: boolean) => Promise<void>) => {
        const { model, failure } = makeFakeModel();
        const ui = useAgentFailure({
            blockId: BLOCK_ID,
            model,
            failure,
            onRetry() {},
            onLoginAgain() {},
            onLoginViaTerminal() {},
            onOpenAccounts() {},
            onNewSession() {},
            onTakeOver,
        });
        return { ui, model };
    };
    const button = (ui: UseAgentFailureResult, label: string) => (ui.row()?.actions ?? []).find((a) => a.label === label);

    it("arms on the first click, takes over on the second, then clears the row", async () => {
        const onTakeOver = vi.fn(async () => {});
        await createRoot(async (dispose) => {
            const { ui } = mount(onTakeOver);
            await Promise.resolve();
            fire("agentfailure", liveElsewhere());
            button(ui, "Take over")!.onClick!(undefined as unknown as MouseEvent);
            expect(onTakeOver).not.toHaveBeenCalled();
            button(ui, "Confirm take over")!.onClick!(undefined as unknown as MouseEvent);
            expect(onTakeOver).toHaveBeenCalledWith(true);
            await Promise.resolve();
            await Promise.resolve();
            expect(ui.row()).toBeNull();
            dispose();
        });
    });

    it("disarms if the confirming click does not come in time", async () => {
        const onTakeOver = vi.fn(async () => {});
        await createRoot(async (dispose) => {
            const { ui } = mount(onTakeOver);
            await Promise.resolve();
            fire("agentfailure", liveElsewhere());
            button(ui, "Take over")!.onClick!(undefined as unknown as MouseEvent);
            vi.advanceTimersByTime(TAKEOVER_CONFIRM_MS + 1);
            expect(button(ui, "Take over")).toBeDefined();
            button(ui, "Take over")!.onClick!(undefined as unknown as MouseEvent);
            expect(onTakeOver).not.toHaveBeenCalled();
            dispose();
        });
    });

    // ReAgent P1 on #3742: arm, then a fresh message is refused again — the
    // new row must need two clicks again, not execute on the first.
    it("a newly observed failure starts disarmed", async () => {
        const onTakeOver = vi.fn(async () => {});
        await createRoot(async (dispose) => {
            const { ui } = mount(onTakeOver);
            await Promise.resolve();
            fire("agentfailure", liveElsewhere());
            button(ui, "Take over")!.onClick!(undefined as unknown as MouseEvent);
            expect(button(ui, "Confirm take over")).toBeDefined();
            fire("agentfailure", liveElsewhere());
            expect(button(ui, "Confirm take over")).toBeUndefined();
            button(ui, "Take over")!.onClick!(undefined as unknown as MouseEvent);
            expect(onTakeOver).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("an externally cleared row takes its armed state with it", async () => {
        const onTakeOver = vi.fn(async () => {});
        await createRoot(async (dispose) => {
            const { ui, model } = mount(onTakeOver);
            await Promise.resolve();
            fire("agentfailure", liveElsewhere());
            button(ui, "Take over")!.onClick!(undefined as unknown as MouseEvent);
            simulateFreshTurnStartClearingFailure(model);
            await Promise.resolve();
            fire("agentfailure", liveElsewhere());
            expect(button(ui, "Take over")).toBeDefined();
            expect(onTakeOver).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("a failed takeover keeps the row and says why", async () => {
        const onTakeOver = vi.fn(async () => {
            throw new Error("The AgentMux instance running Agent3 (channel x) is too old to hand it over.");
        });
        await createRoot(async (dispose) => {
            const { ui } = mount(onTakeOver);
            await Promise.resolve();
            fire("agentfailure", liveElsewhere());
            button(ui, "Take over")!.onClick!(undefined as unknown as MouseEvent);
            button(ui, "Confirm take over")!.onClick!(undefined as unknown as MouseEvent);
            await Promise.resolve();
            await Promise.resolve();
            expect(ui.row()?.title).toBe("Could not take over");
            expect(ui.row()?.detail).toContain("too old to hand it over");
            expect(button(ui, "Take over")).toBeDefined();
            dispose();
        });
    });
});

/** SPEC_ERROR_COPY_EVERYWHERE_2026_09_24.md surfaces 1/2. */
describe("useAgentFailure — Copy error", () => {
    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        writeTextMock.mockReset();
        writeTextMock.mockResolvedValue(undefined);
    });

    const button = (ui: UseAgentFailureResult, label: string) => (ui.row()?.actions ?? []).find((a) => a.label === label);

    it("copies title, meta and detail/stderr, redacted, and shows Copied", async () => {
        await createRoot(async (dispose) => {
            const { ui } = mkUI(vi.fn());
            await Promise.resolve();
            fire("agentfailure", {
                code: "unknown_non_zero",
                title: "Agent run failed",
                detail: "The agent exited with a non-zero status.",
                exitCode: 1,
                retryable: false,
                stderrTail: "Authorization: Bearer ghp_abcdefghijklmnopqrstuvwxyz0123",
            } satisfies AgentFailure);

            button(ui, "Copy details")!.onClick!(undefined as unknown as MouseEvent);
            for (let i = 0; i < 6; i++) await Promise.resolve();

            expect(writeTextMock).toHaveBeenCalledOnce();
            const copied = writeTextMock.mock.calls[0][0] as string;
            expect(copied).toContain("AgentMux error: Agent run failed");
            expect(copied).toContain("exit 1");
            expect(copied).toContain("The agent exited with a non-zero status.");
            expect(copied).not.toContain("ghp_abcdef");
            expect(copied).toContain("[redacted");
            expect(button(ui, "Copied")).toBeDefined();
            dispose();
        });
    });

    it("shows Copy failed when every transport fails", async () => {
        writeTextMock.mockRejectedValue(new Error("no bridge"));
        document.execCommand = vi.fn().mockReturnValue(false);
        await createRoot(async (dispose) => {
            const { ui } = mkUI(vi.fn());
            await Promise.resolve();
            fire("agentfailure", transient());
            button(ui, "Copy error")!.onClick!(undefined as unknown as MouseEvent);
            for (let i = 0; i < 6; i++) await Promise.resolve();
            expect(button(ui, "Copy failed")).toBeDefined();
            dispose();
        });
        delete document.execCommand;
    });

    // ReAgent P2 on #3838: copyState is "same class as expanded/retrying" per
    // useAgentFailure's own doc comment, so a new failure arriving inside the
    // 2s "Copied" window must not leave that label on the NEW failure's row.
    it("resets copyState when a new failure event arrives inside the 2s window", async () => {
        await createRoot(async (dispose) => {
            const { ui } = mkUI(vi.fn());
            await Promise.resolve();
            fire("agentfailure", transient());

            button(ui, "Copy error")!.onClick!(undefined as unknown as MouseEvent);
            for (let i = 0; i < 6; i++) await Promise.resolve();
            expect(button(ui, "Copied")).toBeDefined();

            // A second, distinct failure arrives before the 2s reset fires.
            fire("agentfailure", { code: "overloaded", title: "Overloaded", detail: "529", retryable: true });
            expect(button(ui, "Copied")).toBeUndefined();
            expect(button(ui, "Copy error")).toBeDefined();
            dispose();
        });
    });

    it("resets copyState when the row is dismissed", async () => {
        await createRoot(async (dispose) => {
            const { ui } = mkUI(vi.fn());
            await Promise.resolve();
            fire("agentfailure", transient());
            button(ui, "Copy error")!.onClick!(undefined as unknown as MouseEvent);
            for (let i = 0; i < 6; i++) await Promise.resolve();
            expect(button(ui, "Copied")).toBeDefined();

            const dismiss = ui.row()?.actions.find((a) => a.close);
            dismiss!.onClick!(undefined as unknown as MouseEvent);
            fire("agentfailure", transient());
            expect(button(ui, "Copied")).toBeUndefined();
            expect(button(ui, "Copy error")).toBeDefined();
            dispose();
        });
    });
});

describe("useAgentFailure — a network failure that waits for its API", () => {
    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        __resetListeners();
        vi.useFakeTimers();
    });
    afterEach(() => vi.useRealTimers());

    const counting = (ui: UseAgentFailureResult) => (ui.row()?.actions ?? []).some((a) => a.label?.startsWith("Retry now ("));
    const network = (): AgentFailure => ({ code: "network", title: "Can't reach the API", detail: "", retryable: true });
    const recovery = (over: Partial<NonNullable<Parameters<typeof useAgentFailure>[0]["reconnect"]>> = {}) => ({
        waitsForReconnect: (code: AgentFailure["code"]) => code === "network",
        reconnectHint: () => "retries by itself when the API is back",
        retry: vi.fn(() => true),
        retryBusy: () => false,
        failureDismissed: vi.fn(),
        ...over,
    });

    it("arms no timed retry, shows what happens when the API is back, and retries through the recovery", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const reconnect = recovery();
            const { ui } = mkUI(onRetry, reconnect);
            await Promise.resolve();
            fire("agentfailure", network());
            vi.advanceTimersByTime(600_000);
            expect(reconnect.retry).not.toHaveBeenCalled();
            expect(ui.row()?.meta).toContain("retries by itself when the API is back");
            ui.row()!.actions.find((a) => a.label === "Retry now")!.onClick();
            expect(reconnect.retry).toHaveBeenCalledTimes(1);
            expect(onRetry).not.toHaveBeenCalled();
            // Other transient classes keep their ladder.
            fire("agentfailure", transient());
            expect(counting(ui)).toBe(true);
            dispose();
        });
    });

    it("falls back to its own retry for a turn the recovery doesn't take", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry, recovery({ retry: vi.fn(() => false) }));
            await Promise.resolve();
            fire("agentfailure", network());
            ui.row()!.actions.find((a) => a.label === "Retry now")!.onClick();
            expect(onRetry).toHaveBeenCalledTimes(1);
            dispose();
        });
    });

    it("disables Retry, and keeps the row, while the recovery's retry is on its way", async () => {
        await createRoot(async (dispose) => {
            const reconnect = recovery({ retryBusy: () => true });
            const { ui } = mkUI(vi.fn(), reconnect);
            await Promise.resolve();
            fire("agentfailure", network());
            const retry = ui.row()!.actions.find((a) => a.label === "Retry now")!;
            expect(retry.disabled).toBe(true);
            retry.onClick();
            expect(reconnect.retry).not.toHaveBeenCalled();
            expect(ui.row()).not.toBeNull();
            dispose();
        });
    });

    it("dismissing a network failure drops its turn and the stored failure, so a reload doesn't offer it again", async () => {
        await createRoot(async (dispose) => {
            setBlockMetaMock.mockClear();
            const reconnect = recovery();
            const { ui } = mkUI(vi.fn(), reconnect);
            await Promise.resolve();
            fire("agentfailure", network());
            ui.row()!.actions.find((a) => a.title === "Dismiss")!.onClick();
            expect(setBlockMetaMock).toHaveBeenCalledWith(BLOCK_ID, { "agent:last_failure": null });
            expect(reconnect.failureDismissed).toHaveBeenCalledTimes(1);
            expect(ui.row()).toBeNull();
            // Other classes stay stored: srv routes work by them.
            setBlockMetaMock.mockClear();
            fire("agentfailure", transient());
            ui.row()!.actions.find((a) => a.title === "Dismiss")!.onClick();
            expect(setBlockMetaMock).not.toHaveBeenCalled();
            dispose();
        });
    });

    const openElsewhere = (): AgentFailure => ({
        code: "open_in_other_pane",
        title: "Open in another pane",
        detail: "already open in another pane (block h1)",
        retryable: false,
        holderBlockId: "h1",
    });

    it("dismissing an open_in_other_pane row gives the refused message back to its pane", async () => {
        await createRoot(async (dispose) => {
            restoreRefusedSendMock.mockClear();
            const { ui } = mkUI(vi.fn());
            await Promise.resolve();
            fire("agentfailure", openElsewhere());
            ui.row()!.actions.find((a) => a.title === "Dismiss")!.onClick();
            expect(restoreRefusedSendMock).toHaveBeenCalledWith(BLOCK_ID);
            expect(ui.row()).toBeNull();
            dispose();
        });
    });

    it("dismissing any other row gives a kept message back too", async () => {
        await createRoot(async (dispose) => {
            restoreRefusedSendMock.mockClear();
            rememberRefusedSend(BLOCK_ID, { text: "old", attachments: [] });
            const { ui } = mkUI(vi.fn());
            await Promise.resolve();
            fire("agentfailure", transient());
            ui.row()!.actions.find((a) => a.title === "Dismiss")!.onClick();
            expect(restoreRefusedSendMock).toHaveBeenCalledWith(BLOCK_ID);
            forgetRefusedSend(BLOCK_ID);
            dispose();
        });
    });

    it("keeps the refused message while the row stays, as when the user goes to the other pane", async () => {
        await createRoot(async (dispose) => {
            restoreRefusedSendMock.mockClear();
            const onGoThere = vi.fn();
            const { model, failure } = makeFakeModel();
            const ui = useAgentFailure({
                blockId: BLOCK_ID,
                model,
                failure,
                onRetry() {},
                onLoginAgain() {},
                onLoginViaTerminal() {},
                onOpenAccounts() {},
                onNewSession() {},
                onGoThere,
            });
            await Promise.resolve();
            fire("agentfailure", openElsewhere());
            ui.row()!.actions.find((a) => a.label === "Go there")!.onClick();
            expect(onGoThere).toHaveBeenCalledWith("h1");
            expect(restoreRefusedSendMock).not.toHaveBeenCalled();
            expect(ui.row()).not.toBeNull();
            dispose();
        });
    });

    it("keeps the timed retry for a network failure nothing waits on", async () => {
        await createRoot(async (dispose) => {
            const { ui } = mkUI(vi.fn(), recovery({ waitsForReconnect: () => false }));
            await Promise.resolve();
            fire("agentfailure", network());
            expect(counting(ui)).toBe(true);
            dispose();
        });
    });
});

describe("useAgentFailure follows the live state (SPEC_AGENT_PANE_FAILURE_ROW_FOLLOWS_LIVE_STATE)", () => {
    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        vi.useFakeTimers();
    });
    afterEach(() => vi.useRealTimers());

    const authFailure = (): AgentFailure => ({ code: "auth", title: "Not authenticated", detail: "401", retryable: false });
    const mkLive = (initial: AccountState) => {
        const { model, failure } = makeFakeModel();
        const [account, setAccount] = createSignal<AccountState>(initial);
        const ui = useAgentFailure({
            blockId: BLOCK_ID, model, failure, liveAccount: account,
            onRetry() {}, onLoginAgain() {}, onLoginViaTerminal() {}, onOpenAccounts() {}, onNewSession() {},
        });
        return { ui, setAccount, model };
    };
    const observed = (model: { dispatchPane: { mock: { calls: unknown[][] } } }) =>
        model.dispatchPane.mock.calls.filter((c) => (c[0] as { type: string }).type === "FailureObserved");
    const labels = (ui: UseAgentFailureResult) => (ui.row()?.actions ?? []).map((a) => (a.close ? "close" : a.label ?? a.glyph));

    it("raises nothing at mount for a sign-in failure srv says is over", async () => {
        hub.persistedFailure = authFailure();
        await createRoot(async (dispose) => {
            const { ui } = mkLive("can_work");
            await Promise.resolve();
            expect(ui.row()).toBeNull();
            dispose();
        });
    });

    it("shows a sign-in failure srv still reports, and clears it without a click when the agent can work", async () => {
        hub.persistedFailure = authFailure();
        await createRoot(async (dispose) => {
            const { ui, setAccount } = mkLive("signed_out");
            await Promise.resolve();
            expect(ui.row()).not.toBeNull();
            expect(ui.verdict()).toBe("active");
            setAccount("can_work");
            expect(ui.row()).toBeNull();
            dispose();
        });
    });

    it("waits for srv's state before showing a persisted sign-in failure, then shows it after SEED_WAIT_MS", async () => {
        hub.persistedFailure = authFailure();
        await createRoot(async (dispose) => {
            const { ui } = mkLive("unknown");
            await Promise.resolve();
            expect(ui.row()).toBeNull();
            vi.advanceTimersByTime(SEED_WAIT_MS);
            expect(ui.row()).not.toBeNull();
            dispose();
        });
    });

    it("a live failure that arrives while the stored one waits is not overwritten by it", async () => {
        hub.persistedFailure = authFailure();
        await createRoot(async (dispose) => {
            const { ui, model } = mkLive("unknown");
            await Promise.resolve();
            fire("agentfailure", transient());
            expect(observed(model)).toHaveLength(1);
            vi.advanceTimersByTime(SEED_WAIT_MS);
            expect(observed(model)).toHaveLength(1);
            expect((observed(model)[0][0] as { failure: AgentFailure }).failure.code).toBe("rate_limited");
            expect(ui.row()).not.toBeNull();
            dispose();
        });
    });

    it("a turn that starts while the stored failure waits means it is never raised", async () => {
        hub.persistedFailure = authFailure();
        await createRoot(async (dispose) => {
            const { ui, setAccount, model } = mkLive("unknown");
            await Promise.resolve();
            fireEvent(BLOCK_ID, { type: "turn-started", at: Date.now() } as AgentPaneEvent);
            vi.advanceTimersByTime(SEED_WAIT_MS);
            setAccount("signed_out");
            expect(observed(model)).toHaveLength(0);
            expect(ui.row()).toBeNull();
            dispose();
        });
    });

    it("does not clear a sign-in failure that has just arrived on a state that was already idle", async () => {
        await createRoot(async (dispose) => {
            const { ui, setAccount } = mkLive("can_work");
            await Promise.resolve();
            fire("agentfailure", authFailure());
            expect(ui.row()).not.toBeNull();
            expect(ui.verdict()).toBe("active");
            // srv then marks the agent signed out, and later able to work: that heals it.
            vi.advanceTimersByTime(10);
            setAccount("signed_out");
            expect(ui.row()).not.toBeNull();
            vi.advanceTimersByTime(10);
            setAccount("can_work");
            expect(ui.row()).toBeNull();
            dispose();
        });
    });

    it("a rate limit never offers an account action, whatever srv says", async () => {
        for (const account of ["signed_out", "limited", "can_work", "unknown"] as const) {
            await createRoot(async (dispose) => {
                const { ui } = mkLive(account);
                await Promise.resolve();
                fire("agentfailure", transient());
                const l = labels(ui);
                expect(l.some((x) => /Accounts|Connectors|Use |Log/.test(String(x)))).toBe(false);
                expect(l.some((x) => String(x).startsWith("Retry now"))).toBe(true);
                dispose();
            });
        }
    });

    it("a completed turn clears a failure, and a transient one read at mount is a lapsed note until then", async () => {
        hub.persistedFailure = transient();
        await createRoot(async (dispose) => {
            const { ui } = mkLive("can_work");
            await Promise.resolve();
            expect(ui.verdict()).toBe("lapsed");
            expect(ui.row()!.accent).toBe("idle");
            expect(labels(ui)).toEqual(["Retry", "close"]);
            vi.advanceTimersByTime(5);
            successfulTurnEnded();
            expect(ui.row()).toBeNull();
            dispose();
        });
    });

    it("a failure that finds the retry ladder spent becomes the lapsed note", async () => {
        await createRoot(async (dispose) => {
            const { ui } = mkLive("can_work");
            await Promise.resolve();
            burnBudgetToCap(failingTurn);
            fire("agentfailure", transient());
            expect(ui.verdict()).toBe("lapsed");
            expect(ui.row()!.accent).toBe("idle");
            dispose();
        });
    });
});

// srv keeps a pane's last failure event and sends it again to a window that subscribes anew: after a reload, a
// reconnect, or a pane moved to another window. That copy says `replayed`, and when it was recorded (`atMs`).
describe("useAgentFailure — a replayed failure event is not a new failure (#52719)", () => {
    const NOW = Date.UTC(2026, 11, 24, 12, 0, 0);
    const replayed = (f: AgentFailure, atMs: number) => ({ ...f, atMs, replayed: true });
    const limit = (): AgentFailure => ({
        code: "usage_limit", title: "Usage limit reached", detail: "", retryable: false, resetsAtMs: NOW + 3600_000,
    });
    const overAllRungs = () => vi.advanceTimersByTime(LADDER_MS.reduce((a, b) => a + b, 0) * 2);

    beforeEach(() => {
        hub.handlers.clear();
        hub.persistedFailure = null;
        vi.useFakeTimers();
        vi.setSystemTime(NOW);
        vi.spyOn(Math, "random").mockReturnValue(0.5);
    });
    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    const mkWithAccount = (state: AccountState) => {
        const { model, failure } = makeFakeModel();
        const [account] = createSignal<AccountState>(state);
        const ui = useAgentFailure({
            blockId: BLOCK_ID, model, failure, liveAccount: account,
            onRetry() {}, onLoginAgain() {}, onLoginViaTerminal() {}, onOpenAccounts() {}, onNewSession() {},
        });
        return { ui, model };
    };

    it("after a reload, an old transient failure that is over shows nothing and sends nothing", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve();
            fire("agentfailure", replayed(transient(), NOW - 600_000));
            expect(ui.row()).toBeNull();
            overAllRungs();
            expect(onRetry).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("after a reload, a usage limit that is over is not raised again", async () => {
        await createRoot(async (dispose) => {
            const { ui } = mkWithAccount("can_work");
            await Promise.resolve();
            fire("agentfailure", replayed(limit(), NOW - 600_000));
            expect(ui.row()).toBeNull();
            dispose();
        });
    });

    it("after a reload, the stored failure stays as stored: the replay arms no retry over it", async () => {
        hub.persistedFailure = { ...transient(), atMs: NOW - 600_000 } as AgentFailure;
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve();
            fire("agentfailure", replayed(transient(), NOW - 600_000));
            expect(hasRetryCountdown(ui)).toBe(false);
            overAllRungs();
            expect(onRetry).not.toHaveBeenCalled();
            expect(ui.row()).not.toBeNull();
            dispose();
        });
    });

    it("one recorded while the pane was up and missed is shown, without a retry of its own", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve();
            vi.advanceTimersByTime(60_000);
            fire("agentfailure", replayed(transient(), Date.now() - 1000));
            expect(ui.row()).not.toBeNull();
            expect(hasRetryCountdown(ui)).toBe(false);
            overAllRungs();
            expect(onRetry).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("the replay of a failure the pane already had changes nothing", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve();
            vi.advanceTimersByTime(60_000);
            const atMs = Date.now();
            fire("agentfailure", { ...transient(), atMs });
            ui.row()!.actions.find((a) => a.close)!.onClick!(undefined as unknown as MouseEvent);
            fire("agentfailure", replayed(transient(), atMs));
            expect(ui.row()).toBeNull();
            overAllRungs();
            expect(onRetry).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("one missed while the pane was up whose cause is over is not raised", async () => {
        await createRoot(async (dispose) => {
            const { ui, model } = mkWithAccount("can_work");
            await Promise.resolve();
            vi.advanceTimersByTime(60_000);
            fire("agentfailure", replayed(limit(), Date.now() - 1000));
            expect(ui.row()).toBeNull();
            expect(model.dispatchPane).not.toHaveBeenCalledWith(expect.objectContaining({ type: "FailureObserved" }));
            dispose();
        });
    });

    it("a replay does not overtake a stored failure still waiting for srv's state", async () => {
        hub.persistedFailure = { ...limit(), atMs: NOW - 600_000 } as AgentFailure;
        await createRoot(async (dispose) => {
            const { ui } = mkWithAccount("unknown");
            await Promise.resolve();
            fire("agentfailure", replayed(limit(), NOW - 600_000));
            expect(ui.row()).toBeNull();
            vi.advanceTimersByTime(SEED_WAIT_MS);
            expect(ui.row()).not.toBeNull();
            dispose();
        });
    });

    it("a live failure still arms its retry", async () => {
        await createRoot(async (dispose) => {
            const onRetry = vi.fn();
            const { ui } = mkUI(onRetry);
            await Promise.resolve();
            fire("agentfailure", { ...transient(), atMs: Date.now() });
            expect(hasRetryCountdown(ui)).toBe(true);
            vi.advanceTimersByTime(LADDER_MS[0]);
            expect(onRetry).toHaveBeenCalledTimes(1);
            dispose();
        });
    });
});
