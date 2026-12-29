// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { update } from "./reducer";
import {
    onInitFailed,
    onInitReady,
    onInitStart,
    onReconcileActiveWhileStreaming,
    onReconcileTurnActive,
    onStreamFlushObserved,
    onStreamSubscribe,
    onStreamUnsubscribe,
    onStreamWatchdogTick,
} from "./reducer-lifecycle";
import { mk, ready, streaming } from "./reducer-test-fixtures";
import {
    AgentPaneState,
    LIVENESS_RECOVERY_MS,
    STUCK_THRESHOLD_MS,
} from "./types";

describe("reducer-lifecycle", () => {
    describe("Init lifecycle", () => {
        it("onInitStart is idempotent and returns same state reference", () => {
            const s = mk();
            const res = onInitStart(s);
            expect(res.state).toBe(s);
            expect(res.events).toEqual([]);
        });

        it("onInitReady transitions InitPending to InitReady with historyDamaged", () => {
            const s = mk();
            const res = onInitReady(s, { type: "InitReady", at: 100, historyDamaged: true });
            expect(res.state.initPhase).toEqual({ kind: "InitReady", at: 100, historyDamaged: true });
            expect(res.events).toEqual([{ type: "init-ready" }]);
        });

        it("onInitReady drops duplicate or late InitReady when not InitPending", () => {
            const s0 = update(mk(), { type: "InitReady", at: 100 }).state;
            const res = onInitReady(s0, { type: "InitReady", at: 200 });
            expect(res.state).toBe(s0);
            expect(res.events).toEqual([]);
        });

        it("onInitFailed transitions InitPending to InitFailed", () => {
            const s = mk();
            const res = onInitFailed(s, { type: "InitFailed", at: 100, reason: "network error" });
            expect(res.state.initPhase).toEqual({ kind: "InitFailed", at: 100, reason: "network error" });
            expect(res.events).toEqual([{ type: "init-failed", reason: "network error" }]);
        });

        it("onInitFailed drops late InitFailed once terminal", () => {
            const s0 = update(mk(), { type: "InitReady", at: 100 }).state;
            const res = onInitFailed(s0, { type: "InitFailed", at: 200, reason: "failed" });
            expect(res.state).toBe(s0);
            expect(res.events).toEqual([]);
        });
    });

    describe("Stream lifecycle (Subscribe & Unsubscribe)", () => {
        it("StreamSubscribe promotes Submitting to Streaming with fresh lastEventMs", () => {
            const s0 = ready(100);
            const sSubmitting = update(s0, { type: "TurnStart", at: 110 }).state;
            expect(sSubmitting.turnPhase.kind).toBe("Submitting");

            const res = onStreamSubscribe(sSubmitting, { type: "StreamSubscribe", at: 120 });
            expect(res.state.turnPhase).toEqual({
                kind: "Streaming",
                bufferSize: sSubmitting.streaming.bufferSize,
                toolsActive: 0,
                lastEventMs: 120,
            });
            expect(res.state.lastEventMs).toBe(120);
            expect(res.events).toEqual([{ type: "stream-subscribed", at: 120 }]);
        });

        it("StreamSubscribe refreshes lastEventMs when already Streaming", () => {
            const sStream = streaming(100);
            const res = onStreamSubscribe(sStream, { type: "StreamSubscribe", at: 250 });
            expect(res.state.turnPhase).toEqual({
                ...sStream.turnPhase,
                lastEventMs: 250,
            });
            expect(res.state.lastEventMs).toBe(250);
        });

        it("StreamSubscribe from Disconnected clears disconnect to Idle", () => {
            const s0 = ready(100);
            const sWork = update(s0, { type: "TurnStart", at: 110 }).state;
            const sDisconn = update(sWork, { type: "StreamUnsubscribe", at: 120 }).state;
            expect(sDisconn.turnPhase.kind).toBe("Disconnected");

            const res = onStreamSubscribe(sDisconn, { type: "StreamSubscribe", at: 200 });
            expect(res.state.turnPhase.kind).toBe("Idle");
            expect(res.state.lastEventMs).toBe(200);
        });

        it("StreamUnsubscribe while working transitions to Disconnected and clears sidecars", () => {
            let s = streaming(100);
            s = update(s, { type: "ToolStart", name: "bash", id: "t1", arg: "ls", params: {} }).state;
            s = {
                ...s,
                compacting: { trigger: "auto", startedAt: 100 },
                pendingCompactionPing: { trigger: "auto", startedAt: 100 },
            };

            const res = onStreamUnsubscribe(s, { type: "StreamUnsubscribe", at: 150 });
            expect(res.state.turnPhase).toEqual({
                kind: "Disconnected",
                lastKind: "Streaming",
                lastConnectedAt: 150,
                reason: "stream-unsubscribed",
            });
            expect(res.state.currentTool).toBeNull();
            expect(res.state.currentToolArg).toBeNull();
            expect(res.state.turnTokens).toBeNull();
            expect(res.state.lastEventMs).toBeNull();
            expect(res.state.compacting).toBeNull();
            expect(res.state.pendingCompactionPing).toBeNull();
            expect(res.events).toEqual([
                { type: "stream-unsubscribed", at: 150 },
                { type: "stream-disconnected", at: 150, lastKind: "Streaming", reason: "stream-unsubscribed" },
            ]);
        });

        it("StreamUnsubscribe while Idle with pendingCompactionPing discards stale ping", () => {
            let s = mk();
            s = { ...s, pendingCompactionPing: { trigger: "auto", startedAt: 100 } };

            const res = onStreamUnsubscribe(s, { type: "StreamUnsubscribe", at: 150 });
            expect(res.state.pendingCompactionPing).toBeNull();
            expect(res.events).toEqual([{ type: "stream-unsubscribed", at: 150 }]);
        });

        it("StreamUnsubscribe while Idle with no pending ping is a same-ref no-op", () => {
            const s = mk();
            const res = onStreamUnsubscribe(s, { type: "StreamUnsubscribe", at: 150 });
            expect(res.state).toBe(s);
            expect(res.events).toEqual([]);
        });
    });

    describe("StreamFlushObserved", () => {
        it("drops flush when stream is unsubscribed (lastEventMs is null)", () => {
            const s = mk();
            expect(s.lastEventMs).toBeNull();
            const res = onStreamFlushObserved(s, { type: "StreamFlushObserved", addedCount: 2, at: 100 });
            expect(res.state).toBe(s);
            expect(res.events).toEqual([]);
        });

        it("turnRelevant: false does not bump lastEventMs or promote phase", () => {
            const s = ready(100);
            expect(s.turnPhase.kind).toBe("Idle");
            expect(s.lastEventMs).toBe(100);

            const res = onStreamFlushObserved(s, { type: "StreamFlushObserved", addedCount: 5, at: 200, turnRelevant: false });
            expect(res.state.lastEventMs).toBe(100);
            expect(res.state.turnPhase.kind).toBe("Idle");
            expect(res.events).toEqual([{ type: "stream-flush-observed", addedCount: 5 }]);
        });

        it("clears waitingReason: rate_limited on fresh stream flush", () => {
            let s = streaming(100);
            s = update(s, { type: "ProviderWaiting", reason: "rate_limited", retryAfterMs: 5000, at: 110 }).state;
            expect((s.turnPhase as any).waitingReason).toBe("rate_limited");

            const res = onStreamFlushObserved(s, { type: "StreamFlushObserved", addedCount: 2, at: 150 });
            expect(res.state.turnPhase.kind).toBe("Streaming");
            expect((res.state.turnPhase as any).waitingReason).toBeUndefined();
            expect((res.state.turnPhase as any).retryAfterMs).toBeUndefined();
        });

        it("promotes Done.completed to Streaming only when addedCount > 0", () => {
            let s = streaming(100);
            s = update(s, { type: "TurnEnd", stats: null }).state;
            expect(s.turnPhase.kind).toBe("Done");
            expect((s.turnPhase as any).outcome).toBe("completed");

            // addedCount === 0: does not promote
            const res0 = onStreamFlushObserved(s, { type: "StreamFlushObserved", addedCount: 0, at: 120 });
            expect(res0.state.turnPhase.kind).toBe("Done");

            // addedCount > 0: promotes to Streaming
            const res1 = onStreamFlushObserved(s, { type: "StreamFlushObserved", addedCount: 2, at: 130 });
            expect(res1.state.turnPhase.kind).toBe("Streaming");
        });

        it("does not promote from Done.errored, Done.stopped, Done.interrupted, or Interrupting", () => {
            const nonPromotablePhases: AgentPaneState["turnPhase"][] = [
                { kind: "Done", outcome: "errored", finishedAt: 100 },
                { kind: "Done", outcome: "stopped", finishedAt: 100 },
                { kind: "Done", outcome: "interrupted", finishedAt: 100 },
                { kind: "Interrupting", reason: "user", sigintSentAt: 100 },
            ];

            for (const phase of nonPromotablePhases) {
                const s: AgentPaneState = { ...ready(100), turnPhase: phase };
                const res = onStreamFlushObserved(s, { type: "StreamFlushObserved", addedCount: 3, at: 150 });
                expect(res.state.turnPhase.kind).toBe(phase.kind);
            }
        });

        it("applies pendingCompactionPing retroactively when promoted to Streaming", () => {
            let s = ready(100);
            s = { ...s, pendingCompactionPing: { trigger: "auto", startedAt: 100 } };

            const res = onStreamFlushObserved(s, { type: "StreamFlushObserved", addedCount: 1, at: 150 });
            expect(res.state.turnPhase.kind).toBe("Streaming");
            expect(res.state.compacting).toEqual({ trigger: "auto", startedAt: 100 });
            expect(res.state.pendingCompactionPing).toBeNull();
            expect(res.events).toContainEqual({ type: "compaction-started", trigger: "auto" });
        });
    });

    describe("StreamWatchdogTick", () => {
        it("does nothing when stream is unsubscribed (lastEventMs is null)", () => {
            const s = mk();
            const res = onStreamWatchdogTick(s, { type: "StreamWatchdogTick", nowMs: 500_000 }, 500_000);
            expect(res.state).toBe(s);
            expect(res.events).toEqual([]);
        });

        it("defaults retryAfterMs to 0 when computing recoverThresholdMs under rate limit", () => {
            let s = streaming(100);
            s = {
                ...s,
                turnPhase: {
                    kind: "Streaming",
                    bufferSize: 0,
                    toolsActive: 0,
                    lastEventMs: 100,
                    waitingReason: "rate_limited",
                    retryAfterMs: undefined,
                },
            };

            // At 100 + STUCK_THRESHOLD_MS + 1000 (below LIVENESS_RECOVERY_MS): reports stream-stuck with recoverThresholdMs = LIVENESS_RECOVERY_MS
            const resStuck = onStreamWatchdogTick(
                s,
                { type: "StreamWatchdogTick", nowMs: 100 + STUCK_THRESHOLD_MS + 1000 },
                100 + STUCK_THRESHOLD_MS + 1000
            );
            expect(resStuck.events).toEqual([
                {
                    type: "stream-stuck",
                    idleSinceMs: STUCK_THRESHOLD_MS + 1000,
                    thresholdMs: STUCK_THRESHOLD_MS,
                    recoverThresholdMs: LIVENESS_RECOVERY_MS,
                },
            ]);

            // At 100 + LIVENESS_RECOVERY_MS: recovers
            const resRecovered = onStreamWatchdogTick(
                s,
                { type: "StreamWatchdogTick", nowMs: 100 + LIVENESS_RECOVERY_MS },
                100 + LIVENESS_RECOVERY_MS
            );
            expect(resRecovered.state.turnPhase.kind).toBe("Idle");
            expect(resRecovered.events).toEqual([
                {
                    type: "working-recovered",
                    idleSinceMs: LIVENESS_RECOVERY_MS,
                    thresholdMs: LIVENESS_RECOVERY_MS,
                },
            ]);
        });

        it("suspends watchdog while compacting is active", () => {
            let s = streaming(100);
            s = { ...s, compacting: { trigger: "auto", startedAt: 100 } };

            // Even past liveness threshold (180s), watchdog is suspended
            const res = onStreamWatchdogTick(s, { type: "StreamWatchdogTick", nowMs: 300_000 }, 300_000);
            expect(res.state).toBe(s);
            expect(res.events).toEqual([]);
        });

        it("does nothing when idle time is less than STUCK_THRESHOLD_MS (45s)", () => {
            const s = streaming(100);
            const res = onStreamWatchdogTick(s, { type: "StreamWatchdogTick", nowMs: 100 + STUCK_THRESHOLD_MS - 1 }, 100 + STUCK_THRESHOLD_MS - 1);
            expect(res.state).toBe(s);
            expect(res.events).toEqual([]);
        });

        it("emits stream-stuck when idle >= 45s but < 180s", () => {
            const s = streaming(100);
            const now = 100 + STUCK_THRESHOLD_MS + 5_000;
            const res = onStreamWatchdogTick(s, { type: "StreamWatchdogTick", nowMs: now }, now);
            expect(res.state).toBe(s);
            expect(res.events).toEqual([
                {
                    type: "stream-stuck",
                    idleSinceMs: STUCK_THRESHOLD_MS + 5_000,
                    thresholdMs: STUCK_THRESHOLD_MS,
                    recoverThresholdMs: LIVENESS_RECOVERY_MS,
                },
            ]);
        });

        it("recovers hung Streaming turn with no active tools to Idle after 180s", () => {
            let s = streaming(100);
            s = { ...s, currentTool: "bash", currentToolArg: "ls", turnTokens: { input: 10, output: 20 } };
            const now = 100 + LIVENESS_RECOVERY_MS + 10;

            const res = onStreamWatchdogTick(s, { type: "StreamWatchdogTick", nowMs: now }, now);
            expect(res.state.turnPhase.kind).toBe("Idle");
            expect(res.state.currentTool).toBeNull();
            expect(res.state.currentToolArg).toBeNull();
            expect(res.state.turnTokens).toEqual({ input: 10, output: 20 });
            expect(res.events).toEqual([
                {
                    type: "working-recovered",
                    idleSinceMs: LIVENESS_RECOVERY_MS + 10,
                    thresholdMs: LIVENESS_RECOVERY_MS,
                },
            ]);
        });

        it("delays recovery by retryAfterMs when waitingReason is rate_limited", () => {
            let s = streaming(100);
            s = update(s, { type: "ProviderWaiting", reason: "rate_limited", retryAfterMs: 30_000, at: 100 }).state;

            // Idle for 190s: > 180s, but < 30s + 180s (210s) => not yet recovered!
            const nowBefore = 100 + LIVENESS_RECOVERY_MS + 10_000;
            const resBefore = onStreamWatchdogTick(s, { type: "StreamWatchdogTick", nowMs: nowBefore }, nowBefore);
            expect(resBefore.state.turnPhase.kind).toBe("Streaming");
            expect(resBefore.events[0]).toMatchObject({
                type: "stream-stuck",
                recoverThresholdMs: 30_000 + LIVENESS_RECOVERY_MS,
            });

            // Idle for 215s: >= 210s => recovers to Idle!
            const nowAfter = 100 + 30_000 + LIVENESS_RECOVERY_MS + 5_000;
            const resAfter = onStreamWatchdogTick(s, { type: "StreamWatchdogTick", nowMs: nowAfter }, nowAfter);
            expect(resAfter.state.turnPhase.kind).toBe("Idle");
            expect(resAfter.events[0]).toMatchObject({
                type: "working-recovered",
                thresholdMs: 30_000 + LIVENESS_RECOVERY_MS,
            });
        });

        it("does not recover when toolsActive > 0", () => {
            let s = streaming(100);
            s = { ...s, turnPhase: { kind: "Streaming", bufferSize: 0, toolsActive: 1, lastEventMs: 100 } };
            const now = 100 + LIVENESS_RECOVERY_MS + 50_000;

            const res = onStreamWatchdogTick(s, { type: "StreamWatchdogTick", nowMs: now }, now);
            expect(res.state.turnPhase.kind).toBe("Streaming");
            expect(res.events[0].type).toBe("stream-stuck");
        });
    });

    describe("ReconcileTurnActive", () => {
        it("onReconcileActiveWhileStreaming updates lastEventMs while Streaming", () => {
            const s = streaming(100);
            const res = onReconcileActiveWhileStreaming(s, { type: "ReconcileTurnActive", active: true, at: 200 });
            expect(res).not.toBeNull();
            expect(res!.state.lastEventMs).toBe(200);
            expect((res!.state.turnPhase as any).lastEventMs).toBe(200);
        });

        it("onReconcileActiveWhileStreaming returns null if rate-limited or unsubscribed", () => {
            let s = streaming(100);
            s = update(s, { type: "ProviderWaiting", reason: "rate_limited", retryAfterMs: 5000, at: 100 }).state;
            expect(onReconcileActiveWhileStreaming(s, { type: "ReconcileTurnActive", active: true, at: 200 })).toBeNull();

            const sUnsub: AgentPaneState = { ...streaming(100), lastEventMs: null };
            expect(onReconcileActiveWhileStreaming(sUnsub, { type: "ReconcileTurnActive", active: true, at: 200 })).toBeNull();
        });

        it("onReconcileTurnActive(active: true) promotes from Idle to Streaming", () => {
            const s = mk();
            const res = onReconcileTurnActive(s, { type: "ReconcileTurnActive", active: true, at: 300 });
            expect(res.state.turnPhase).toEqual({
                kind: "Streaming",
                bufferSize: 0,
                toolsActive: 0,
                lastEventMs: 300,
            });
            expect(res.events).toEqual([{ type: "turn-active-reconciled" }]);
        });

        it("onReconcileTurnActive(active: true) promotes from Done.completed to Streaming", () => {
            const s: AgentPaneState = {
                ...ready(100),
                turnPhase: { kind: "Done", outcome: "completed", finishedAt: 200 },
            };
            const res = onReconcileTurnActive(s, { type: "ReconcileTurnActive", active: true, at: 350 });
            expect(res.state.turnPhase.kind).toBe("Streaming");
            expect((res.state.turnPhase as any).lastEventMs).toBe(350);
            expect(res.events).toEqual([{ type: "turn-active-reconciled" }]);
        });

        it("onReconcileTurnActive(active: true) applies pendingCompactionPing retroactively", () => {
            const s: AgentPaneState = {
                ...mk(),
                pendingCompactionPing: { trigger: "manual", startedAt: 250 },
            };
            const res = onReconcileTurnActive(s, { type: "ReconcileTurnActive", active: true, at: 400 });
            expect(res.state.turnPhase.kind).toBe("Streaming");
            expect(res.state.compacting).toEqual({ trigger: "manual", startedAt: 250 });
            expect(res.state.pendingCompactionPing).toBeNull();
            expect(res.events).toEqual([
                { type: "turn-active-reconciled" },
                { type: "compaction-started", trigger: "manual" },
            ]);
        });

        it("onReconcileTurnActive(active: true) does not promote from non-promotable phases", () => {
            const nonPromotable: AgentPaneState["turnPhase"][] = [
                { kind: "Done", outcome: "errored", finishedAt: 100 },
                { kind: "Done", outcome: "stopped", finishedAt: 100 },
                { kind: "Done", outcome: "interrupted", finishedAt: 100 },
                { kind: "Submitting", submittedAt: 100, pendingContent: "test" },
                { kind: "Streaming", bufferSize: 10, toolsActive: 0, lastEventMs: 100 },
                { kind: "Interrupting", reason: "user", sigintSentAt: 100 },
                { kind: "Disconnected", lastKind: "Streaming", lastConnectedAt: 100, reason: "stream-unsubscribed" },
            ];

            for (const phase of nonPromotable) {
                const s: AgentPaneState = { ...ready(100), turnPhase: phase };
                const res = onReconcileTurnActive(s, { type: "ReconcileTurnActive", active: true, at: 200 });
                expect(res.state).toBe(s);
                expect(res.events).toEqual([]);
            }
        });

        it("onReconcileTurnActive(active: false) demotes stuck Streaming to Idle and settles activity", () => {
            let s = streaming(100);
            s = {
                ...s,
                currentTool: "grep",
                compacting: { trigger: "auto", startedAt: 100 },
                pendingCompactionPing: { trigger: "auto", startedAt: 100 },
            };

            const res = onReconcileTurnActive(s, { type: "ReconcileTurnActive", active: false, at: 200 });
            expect(res.state.turnPhase.kind).toBe("Idle");
            expect(res.state.currentTool).toBeNull();
            expect(res.state.compacting).toBeNull();
            expect(res.state.pendingCompactionPing).toBeNull();
            expect(res.events).toEqual([{ type: "turn-inactive-reconciled", at: 200 }]);
        });

        it("onReconcileTurnActive(active: false) on non-Streaming clears pendingCompactionPing if present", () => {
            let s = mk();
            s = { ...s, pendingCompactionPing: { trigger: "auto", startedAt: 100 } };

            const res = onReconcileTurnActive(s, { type: "ReconcileTurnActive", active: false, at: 200 });
            expect(res.state.pendingCompactionPing).toBeNull();
            expect(res.events).toEqual([{ type: "turn-inactive-reconciled", at: 200 }]);
        });
    });
});
