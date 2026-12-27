// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { update } from "./reducer";
import { mk, ready, streaming } from "./reducer-test-fixtures";
import type { AgentPaneState } from "./types";

describe("reducer-pending: messages waiting to be sent and provider waiting", () => {
    describe("PendingMessageQueued", () => {
        it("enqueues a pending message with its text, timestamp, and flags", () => {
            const s0 = ready();
            const r = update(s0, {
                type: "PendingMessageQueued",
                id: "m1",
                text: "hello world",
                at: 1000,
                enqueuedWhileBusy: true,
                attachments: [{ id: "att-1", name: "one.png" }, { id: "att-2", name: "two.png" }],
                system: true,
                resend: true,
            });

            expect(r.state.pending).toHaveLength(1);
            expect(r.state.pending[0]).toEqual({
                id: "m1",
                text: "hello world",
                createdAt: 1000,
                enqueuedWhileBusy: true,
                attachments: [{ id: "att-1", name: "one.png" }, { id: "att-2", name: "two.png" }],
                system: true,
                resend: true,
            });
            expect(r.events).toEqual([{ type: "pending-queued", id: "m1" }]);
        });

        it("omits optional attachments, system, and resend flags when falsy/empty", () => {
            const s0 = ready();
            const r = update(s0, {
                type: "PendingMessageQueued",
                id: "m1",
                text: "minimal message",
                at: 1000,
                enqueuedWhileBusy: false,
            });

            expect(r.state.pending[0]).toEqual({
                id: "m1",
                text: "minimal message",
                createdAt: 1000,
                enqueuedWhileBusy: false,
            });
            expect(r.state.pending[0].attachments).toBeUndefined();
            expect(r.state.pending[0].system).toBeUndefined();
            expect(r.state.pending[0].resend).toBeUndefined();
        });

        it("preserves the order of existing pending messages when appending", () => {
            const s0 = ready();
            const s1 = update(s0, { type: "PendingMessageQueued", id: "m1", text: "first", at: 100, enqueuedWhileBusy: false }).state;
            const s2 = update(s1, { type: "PendingMessageQueued", id: "m2", text: "second", at: 200, enqueuedWhileBusy: false }).state;
            const s3 = update(s2, { type: "PendingMessageQueued", id: "m3", text: "third", at: 300, enqueuedWhileBusy: false }).state;

            expect(s3.pending.map((m) => m.id)).toEqual(["m1", "m2", "m3"]);
            expect(s3.pending.map((m) => m.text)).toEqual(["first", "second", "third"]);
        });
    });

    describe("PendingMessageFlushStarted", () => {
        it("marks only the target entry as flushing and leaves other messages unchanged in order", () => {
            let s: AgentPaneState = ready();
            s = update(s, { type: "PendingMessageQueued", id: "m1", text: "first", at: 100, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m2", text: "second", at: 200, enqueuedWhileBusy: false }).state;

            const r = update(s, { type: "PendingMessageFlushStarted", id: "m1" });

            expect(r.state.pending).toHaveLength(2);
            expect(r.state.pending[0].id).toBe("m1");
            expect(r.state.pending[0].flushing).toBe(true);
            expect(r.state.pending[1].id).toBe("m2");
            expect(r.state.pending[1].flushing).toBeUndefined();
            expect(r.events).toEqual([{ type: "pending-flush-started", id: "m1" }]);
        });

        it("returns identical state object and empty events for an unknown id", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const r = update(s0, { type: "PendingMessageFlushStarted", id: "unknown" });

            expect(r.state).toBe(s0);
            expect(r.events).toEqual([]);
        });

        it("returns identical state object and empty events when called twice on the same id", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const s1 = update(s0, { type: "PendingMessageFlushStarted", id: "m1" }).state;
            const r2 = update(s1, { type: "PendingMessageFlushStarted", id: "m1" });

            expect(r2.state).toBe(s1);
            expect(r2.events).toEqual([]);
        });
    });

    describe("PendingMessageDelivered", () => {
        it("records delivered timestamp on only the target entry and leaves others unchanged", () => {
            let s: AgentPaneState = ready();
            s = update(s, { type: "PendingMessageQueued", id: "m1", text: "first", at: 100, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m2", text: "second", at: 200, enqueuedWhileBusy: false }).state;

            const r = update(s, { type: "PendingMessageDelivered", id: "m1", at: 500 });

            expect(r.state.pending).toHaveLength(2);
            expect(r.state.pending[0].id).toBe("m1");
            expect(r.state.pending[0].delivered).toBe(500);
            expect(r.state.pending[1].id).toBe("m2");
            expect(r.state.pending[1].delivered).toBeUndefined();
            expect(r.events).toEqual([{ type: "pending-delivered", id: "m1" }]);
        });

        it("returns identical state object and empty events for an unknown id", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const r = update(s0, { type: "PendingMessageDelivered", id: "unknown", at: 500 });

            expect(r.state).toBe(s0);
            expect(r.events).toEqual([]);
        });

        it("returns identical state object and empty events when already delivered", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const s1 = update(s0, { type: "PendingMessageDelivered", id: "m1", at: 500 }).state;
            const r2 = update(s1, { type: "PendingMessageDelivered", id: "m1", at: 600 });

            expect(r2.state).toBe(s1);
            expect(r2.state.pending[0].delivered).toBe(500);
            expect(r2.events).toEqual([]);
        });
    });

    describe("PendingMessageWaiting", () => {
        it("records waiting.ahead on the pending entry and emits event", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const r = update(s0, { type: "PendingMessageWaiting", id: "m1", ahead: 2 });

            expect(r.state.pending[0].waiting).toEqual({ ahead: 2 });
            expect(r.events).toEqual([{ type: "pending-waiting", id: "m1", ahead: 2 }]);
        });

        it("returns identical state object and empty events for an unknown id", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const r = update(s0, { type: "PendingMessageWaiting", id: "unknown", ahead: 2 });

            expect(r.state).toBe(s0);
            expect(r.events).toEqual([]);
        });

        it("returns identical state object and empty events when called twice with the same ahead count", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const s1 = update(s0, { type: "PendingMessageWaiting", id: "m1", ahead: 3 }).state;
            const r2 = update(s1, { type: "PendingMessageWaiting", id: "m1", ahead: 3 });

            expect(r2.state).toBe(s1);
            expect(r2.events).toEqual([]);
        });

        it("updates and emits event when ahead count changes", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const s1 = update(s0, { type: "PendingMessageWaiting", id: "m1", ahead: 3 }).state;
            const r2 = update(s1, { type: "PendingMessageWaiting", id: "m1", ahead: 2 });

            expect(r2.state.pending[0].waiting).toEqual({ ahead: 2 });
            expect(r2.events).toEqual([{ type: "pending-waiting", id: "m1", ahead: 2 }]);
        });
    });

    describe("PendingMessageAccepted", () => {
        it("returns wasPresent=false and leaves state untouched for unknown id", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const r = update(s0, { type: "PendingMessageAccepted", id: "unknown" });

            expect(r.state).toBe(s0);
            expect(r.events).toEqual([{ type: "pending-accepted", id: "unknown", wasPresent: false }]);
        });

        it("removes accepted message and decrements ahead for waiting messages behind it", () => {
            let s: AgentPaneState = ready();
            s = update(s, { type: "PendingMessageQueued", id: "m1", text: "first", at: 100, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageWaiting", id: "m1", ahead: 0 }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m2", text: "second", at: 200, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageWaiting", id: "m2", ahead: 2 }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m3", text: "third", at: 300, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageWaiting", id: "m3", ahead: 3 }).state;

            const r = update(s, { type: "PendingMessageAccepted", id: "m1" });

            expect(r.state.pending.map((m) => m.id)).toEqual(["m2", "m3"]);
            expect(r.state.pending[0].waiting).toEqual({ ahead: 1 });
            expect(r.state.pending[1].waiting).toEqual({ ahead: 2 });
            expect(r.events).toEqual([{ type: "pending-accepted", id: "m1", wasPresent: true }]);
        });

        it("never decrements ahead below 0", () => {
            let s: AgentPaneState = ready();
            s = update(s, { type: "PendingMessageQueued", id: "m1", text: "first", at: 100, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageWaiting", id: "m1", ahead: 0 }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m2", text: "second", at: 200, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageWaiting", id: "m2", ahead: 0 }).state;

            const r = update(s, { type: "PendingMessageAccepted", id: "m1" });

            expect(r.state.pending[0].waiting?.ahead).toBe(0);
        });

        it("a message behind it that was never told it waits must not get a number", () => {
            let s: AgentPaneState = ready();
            s = update(s, { type: "PendingMessageQueued", id: "m1", text: "first", at: 100, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageWaiting", id: "m1", ahead: 0 }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m2", text: "second", at: 200, enqueuedWhileBusy: false }).state;
            // m2 has no waiting info

            const r = update(s, { type: "PendingMessageAccepted", id: "m1" });

            expect(r.state.pending).toHaveLength(1);
            expect(r.state.pending[0].id).toBe("m2");
            expect(r.state.pending[0].waiting).toBeUndefined();
        });

        it("does not decrement ahead when the accepted message was not in srv's queue", () => {
            let s: AgentPaneState = ready();
            s = update(s, { type: "PendingMessageQueued", id: "m1", text: "first", at: 100, enqueuedWhileBusy: false }).state;
            // m1 was NOT marked waiting
            s = update(s, { type: "PendingMessageQueued", id: "m2", text: "second", at: 200, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageWaiting", id: "m2", ahead: 3 }).state;

            const r = update(s, { type: "PendingMessageAccepted", id: "m1" });

            expect(r.state.pending.map((m) => m.id)).toEqual(["m2"]);
            expect(r.state.pending[0].waiting?.ahead).toBe(3);
        });

        it("preserves relative order of remaining messages", () => {
            let s: AgentPaneState = ready();
            s = update(s, { type: "PendingMessageQueued", id: "m1", text: "one", at: 10, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m2", text: "two", at: 20, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m3", text: "three", at: 30, enqueuedWhileBusy: false }).state;

            const r = update(s, { type: "PendingMessageAccepted", id: "m2" });

            expect(r.state.pending.map((m) => m.id)).toEqual(["m1", "m3"]);
            expect(r.state.pending.map((m) => m.text)).toEqual(["one", "three"]);
        });
    });

    describe("PendingMessageRejected", () => {
        it("returns wasPresent=false and leaves state untouched for unknown id", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const r = update(s0, { type: "PendingMessageRejected", id: "unknown" });

            expect(r.state).toBe(s0);
            expect(r.events).toEqual([{ type: "pending-rejected", id: "unknown", wasPresent: false }]);
        });

        it("removes rejected message and keeps remaining messages and their order", () => {
            let s: AgentPaneState = ready();
            s = update(s, { type: "PendingMessageQueued", id: "m1", text: "first", at: 100, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m2", text: "second", at: 200, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m3", text: "third", at: 300, enqueuedWhileBusy: false }).state;

            const r = update(s, { type: "PendingMessageRejected", id: "m2" });

            expect(r.state.pending.map((m) => m.id)).toEqual(["m1", "m3"]);
            expect(r.state.pending.map((m) => m.text)).toEqual(["first", "third"]);
            expect(r.events).toEqual([{ type: "pending-rejected", id: "m2", wasPresent: true }]);
        });
    });

    describe("PendingMessageExpired", () => {
        it("returns wasPresent=false for unknown id", () => {
            const s0 = update(ready(), { type: "PendingMessageQueued", id: "m1", text: "hello", at: 100, enqueuedWhileBusy: false }).state;
            const r = update(s0, { type: "PendingMessageExpired", id: "unknown" }, 2000);

            expect(r.state).toBe(s0);
            expect(r.events).toEqual([
                {
                    type: "pending-expired",
                    id: "unknown",
                    queuedAt: 0,
                    ageMs: 0,
                    wasPresent: false,
                },
            ]);
        });

        it("removes expired entry when not waiting in srv queue and reports ageMs while keeping other messages", () => {
            let s: AgentPaneState = ready();
            s = update(s, { type: "PendingMessageQueued", id: "m1", text: "first", at: 500, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageQueued", id: "m2", text: "second", at: 600, enqueuedWhileBusy: false }).state;

            const r = update(s, { type: "PendingMessageExpired", id: "m1" }, 1500);

            expect(r.state.pending).toHaveLength(1);
            expect(r.state.pending[0].id).toBe("m2");
            expect(r.events).toEqual([
                {
                    type: "pending-expired",
                    id: "m1",
                    queuedAt: 500,
                    ageMs: 1000,
                    wasPresent: true,
                },
            ]);
        });

        it("does NOT expire a message that is waiting in srv's queue", () => {
            let s: AgentPaneState = ready();
            s = update(s, { type: "PendingMessageQueued", id: "m1", text: "queued", at: 500, enqueuedWhileBusy: false }).state;
            s = update(s, { type: "PendingMessageWaiting", id: "m1", ahead: 1 }).state;

            const r = update(s, { type: "PendingMessageExpired", id: "m1" }, 5000);

            expect(r.state).toBe(s);
            expect(r.state.pending).toHaveLength(1);
            expect(r.state.pending[0].id).toBe("m1");
            expect(r.events).toEqual([]);
        });
    });

    describe("onProviderWaiting", () => {
        it("returns unchanged state and empty events when lastEventMs is null", () => {
            const s0: AgentPaneState = { ...mk(), lastEventMs: null };
            const r = update(s0, { type: "ProviderWaiting", at: 1000, reason: "rate_limited", retryAfterMs: 5000 });

            expect(r.state).toBe(s0);
            expect(r.events).toEqual([]);
        });

        it("updates lastEventMs but leaves turnPhase untouched when not streaming", () => {
            const s0: AgentPaneState = { ...ready(100), lastEventMs: 100 };
            expect(s0.turnPhase.kind).toBe("Idle");

            const r = update(s0, { type: "ProviderWaiting", at: 2000, reason: "rate_limited", retryAfterMs: 5000 });

            expect(r.state.lastEventMs).toBe(2000);
            expect(r.state.turnPhase).toEqual(s0.turnPhase);
            expect(r.events).toEqual([{ type: "provider-waiting", reason: "rate_limited" }]);
        });

        it("updates turnPhase with waitingReason, retryAfterMs, and calculates retryAtMs = at + retryAfterMs when streaming with retry", () => {
            const s0 = streaming(100);
            expect(s0.turnPhase.kind).toBe("Streaming");

            const r = update(s0, { type: "ProviderWaiting", at: 1500, reason: "rate_limited", retryAfterMs: 3000 });

            expect(r.state.lastEventMs).toBe(1500);
            expect(r.state.turnPhase.kind).toBe("Streaming");
            if (r.state.turnPhase.kind === "Streaming") {
                expect(r.state.turnPhase.lastEventMs).toBe(1500);
                expect(r.state.turnPhase.waitingReason).toBe("rate_limited");
                expect(r.state.turnPhase.retryAfterMs).toBe(3000);
                expect(r.state.turnPhase.retryAtMs).toBe(4500); // 1500 + 3000, not 1500 - 3000
            }
            expect(r.events).toEqual([{ type: "provider-waiting", reason: "rate_limited" }]);
        });

        it("sets retryAfterMs and retryAtMs to null when retryAfterMs is null/omitted", () => {
            const s0 = streaming(100);
            expect(s0.turnPhase.kind).toBe("Streaming");

            const r = update(s0, { type: "ProviderWaiting", at: 2000, reason: "rate_limited", retryAfterMs: null });

            expect(r.state.lastEventMs).toBe(2000);
            expect(r.state.turnPhase.kind).toBe("Streaming");
            if (r.state.turnPhase.kind === "Streaming") {
                expect(r.state.turnPhase.lastEventMs).toBe(2000);
                expect(r.state.turnPhase.waitingReason).toBe("rate_limited");
                expect(r.state.turnPhase.retryAfterMs).toBeNull();
                expect(r.state.turnPhase.retryAtMs).toBeNull();
            }
            expect(r.events).toEqual([{ type: "provider-waiting", reason: "rate_limited" }]);
        });
    });
});
