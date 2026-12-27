// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    onContextInvalidated,
    onContextModelSwitched,
    onContextReported,
    onContextWindowsReported,
    onReconcileContextFromHistory,
} from "./reducer-context";
import { liveReading, mk } from "./reducer-test-fixtures";
import type { AgentPaneState } from "./types";

describe("reducer-context", () => {
    describe("onReconcileContextFromHistory", () => {
        it("seeds context reading from history and clears contextSeedable", () => {
            const s0 = mk();
            expect(s0.contextSeedable).toBe(true);

            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                tokens: 12_500,
                model: "claude-3-7-sonnet",
                at: 1_000,
                reportedWindows: { "claude-3-7-sonnet": 200_000 },
            });

            expect(res.state.context).toMatchObject({
                tokens: 12_500,
                model: "claude-3-7-sonnet",
                window: 200_000,
                windowSource: "reported",
                source: "history",
                at: 1_000,
            });
            expect(res.state.contextSeedable).toBe(false);
            expect(res.state.lastContextModel).toBe("claude-3-7-sonnet");
            expect(res.events).toEqual([
                { type: "context-reconciled-at-mount", tokens: 12_500 },
            ]);
        });

        it("inherits state.lastContextModel when command.model is omitted", () => {
            const s0 = { ...mk(), lastContextModel: "gpt-4o" };
            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                tokens: 8_000,
            });

            expect(res.state.context?.model).toBe("gpt-4o");
            expect(res.state.lastContextModel).toBe("gpt-4o");
        });

        it("handles null/undefined model when neither command nor state has one", () => {
            const s0 = mk();
            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                tokens: 5_000,
            });

            expect(res.state.context?.model).toBeNull();
            expect(res.state.lastContextModel).toBeNull();
        });

        it("rejects implausible reading with negative tokens without seeding context", () => {
            const s0 = mk();
            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                tokens: -50,
                model: "unknown-custom-model",
            });

            expect(res.state.context).toBeNull();
            expect(res.state).toBe(s0);
            expect(res.events).toEqual([
                {
                    type: "context-reading-rejected",
                    tokens: -50,
                    window: null,
                    model: "unknown-custom-model",
                    source: "history",
                    reason: "tokens is not a positive integer",
                },
            ]);
        });

        it("rejects implausible reading when tokens exceed window and preserves reportedWindows", () => {
            const s0 = mk();
            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                tokens: 2_500_000,
                model: "claude-3-7-sonnet",
                reportedWindows: { "claude-3-7-sonnet": 200_000 },
            });

            expect(res.state.context).toBeNull();
            expect(res.state.reportedContextWindows).toEqual({ "claude-3-7-sonnet": 200_000 });
            expect(res.state).not.toBe(s0);
            expect(res.events).toEqual([
                {
                    type: "context-reading-rejected",
                    tokens: 2_500_000,
                    window: 200_000,
                    model: "claude-3-7-sonnet",
                    source: "history",
                    reason: "tokens exceed the window",
                },
            ]);
        });

        it("does not seed when contextSeedable is false and returns same state reference when windows unchanged", () => {
            const s0 = { ...mk(), contextSeedable: false };
            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                tokens: 20_000,
                model: "claude-3-7-sonnet",
            });

            expect(res.state).toBe(s0);
            expect(res.events).toEqual([]);
        });

        it("does not seed when command.tokens is omitted and returns same state when windows unchanged", () => {
            const s0 = mk();
            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
            });

            expect(res.state).toBe(s0);
            expect(res.events).toEqual([]);
        });

        it("preserves known lastContextModel when history specifies a different model", () => {
            const s0 = { ...mk(), lastContextModel: "known-model" };
            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                tokens: 10_000,
                model: "history-model",
            });

            expect(res.state.lastContextModel).toBe("known-model");
        });

        it("prefers learned context window over smaller reported window on history reconcile", () => {
            const s0: AgentPaneState = {
                ...mk(),
                reportedContextWindows: { "custom-model": 200_000 },
                learnedContextWindows: { "custom-model": 500_000 },
            };

            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                tokens: 15_000,
                model: "custom-model",
            });

            expect(res.state.context?.window).toBe(500_000);
            expect(res.state.context?.windowSource).toBe("learned");
        });

        it("does not re-emit rejected event when history reconcile rewindows an already-implausible reading", () => {
            const s0: AgentPaneState = {
                ...mk(),
                contextSeedable: false,
                context: liveReading(-50, { model: "custom-model" }),
            };

            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                reportedWindows: { "custom-model": 100_000 },
            });

            expect(res.events).toEqual([]);
        });

        it("merges reported windows even when not seedable and preserves live precedence", () => {
            const s0: AgentPaneState = {
                ...mk(),
                contextSeedable: false,
                reportedContextWindows: { "claude-3-7-sonnet": 200_000, liveOnly: 150_000 },
            };

            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                tokens: 10_000,
                reportedWindows: { "claude-3-7-sonnet": 100_000, historyOnly: 80_000 },
            });

            // Live reported window (200_000) stays on top of history window (100_000)
            expect(res.state.reportedContextWindows).toEqual({
                "claude-3-7-sonnet": 200_000,
                liveOnly: 150_000,
                historyOnly: 80_000,
            });
            expect(res.state.context).toBeNull();
        });

        it("rewindows existing plausible reading and emits rejected event if window shrinks below tokens", () => {
            const s0: AgentPaneState = {
                ...mk(),
                contextSeedable: false,
                context: liveReading(150_000, { model: "custom-model" }),
            };

            const res = onReconcileContextFromHistory(s0, {
                type: "ReconcileContextFromHistory",
                reportedWindows: { "custom-model": 100_000 },
            });

            expect(res.state.context?.window).toBe(100_000);
            expect(res.events).toEqual([
                expect.objectContaining({
                    type: "context-reading-rejected",
                    tokens: 150_000,
                    window: 100_000,
                    reason: "tokens exceed the window",
                }),
            ]);
        });
    });

    describe("onContextWindowsReported", () => {
        it("returns same state reference when windows are unchanged", () => {
            const s0: AgentPaneState = {
                ...mk(),
                reportedContextWindows: { "claude-3-7-sonnet": 200_000 },
            };

            const res = onContextWindowsReported(s0, {
                type: "ContextWindowsReported",
                windows: { "claude-3-7-sonnet": 200_000 },
            });

            expect(res.state).toBe(s0);
            expect(res.events).toEqual([]);
        });

        it("merges new windows and rewindows existing context reading", () => {
            const s0: AgentPaneState = {
                ...mk(),
                reportedContextWindows: { "m1": 100_000 },
                context: liveReading(50_000, { model: "m2", window: null }),
            };

            const res = onContextWindowsReported(s0, {
                type: "ContextWindowsReported",
                windows: { "m2": 250_000 },
            });

            expect(res.state.reportedContextWindows).toEqual({ m1: 100_000, m2: 250_000 });
            expect(res.state.context?.window).toBe(250_000);
            expect(res.state.context?.windowSource).toBe("reported");
        });

        it("preserves learned window over smaller reported window on ContextWindowsReported", () => {
            const s0: AgentPaneState = {
                ...mk(),
                learnedContextWindows: { "m-learned": 500_000 },
                context: liveReading(10_000, { model: "m-learned", window: 500_000, windowSource: "learned" }),
            };

            const res = onContextWindowsReported(s0, {
                type: "ContextWindowsReported",
                windows: { "m-learned": 200_000 },
            });

            expect(res.state.context?.window).toBe(500_000);
            expect(res.state.context?.windowSource).toBe("learned");
        });

        it("does not re-emit rejected event when ContextWindowsReported updates an already-implausible reading", () => {
            const s0: AgentPaneState = {
                ...mk(),
                context: liveReading(-100, { model: "m1" }),
            };

            const res = onContextWindowsReported(s0, {
                type: "ContextWindowsReported",
                windows: { m1: 200_000 },
            });

            expect(res.events).toEqual([]);
        });
    });

    describe("onContextReported", () => {
        it("records live reading, clears contextSeedable, and sets lastContextModel", () => {
            const s0 = mk();
            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: 42_000, model: "claude-3-7-sonnet" },
                12_345
            );

            expect(res.state.context).toMatchObject({
                tokens: 42_000,
                model: "claude-3-7-sonnet",
                source: "live",
                at: 12_345,
            });
            expect(res.state.contextSeedable).toBe(false);
            expect(res.state.lastContextModel).toBe("claude-3-7-sonnet");
        });

        it("falls back to state.lastContextModel when command.model is omitted", () => {
            const s0 = { ...mk(), lastContextModel: "gpt-4o" };
            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: 15_000 },
                5_000
            );

            expect(res.state.context?.model).toBe("gpt-4o");
            expect(res.state.lastContextModel).toBe("gpt-4o");
        });

        it("records command.window under model when both are provided", () => {
            const s0 = mk();
            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: 20_000, model: "claude-3-7-sonnet", window: 200_000 },
                5_000
            );

            expect(res.state.reportedContextWindows).toEqual({ "claude-3-7-sonnet": 200_000 });
            expect(res.state.context?.window).toBe(200_000);
            expect(res.state.context?.windowSource).toBe("reported");
        });

        it("records window under lastContextModel when command.model is omitted", () => {
            const s0 = { ...mk(), lastContextModel: "prior-model" };
            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: 10_000, window: 350_000 },
                5_000
            );

            expect(res.state.reportedContextWindows).toEqual({ "prior-model": 350_000 });
            expect(res.state.context?.window).toBe(350_000);
        });

        it("merges live reported window with existing reported windows without dropping others", () => {
            const s0: AgentPaneState = {
                ...mk(),
                reportedContextWindows: { "model-a": 100_000 },
            };

            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: 15_000, model: "model-b", window: 200_000 },
                5_000
            );

            expect(res.state.reportedContextWindows).toEqual({
                "model-a": 100_000,
                "model-b": 200_000,
            });
        });

        it("prefers learned window over smaller reported window on ContextReported", () => {
            const s0: AgentPaneState = {
                ...mk(),
                reportedContextWindows: { "custom-model": 200_000 },
                learnedContextWindows: { "custom-model": 500_000 },
            };

            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: 20_000, model: "custom-model" },
                5_000
            );

            expect(res.state.context?.window).toBe(500_000);
            expect(res.state.context?.windowSource).toBe("learned");
        });

        it("does not emit rejected event when first ContextReported on empty state is implausible", () => {
            const s0 = mk(); // context is null, never had plausible reading
            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: -50, model: "m1" },
                5_000
            );

            expect(res.events).toEqual([]);
        });

        it("does not update reportedContextWindows when command.window is omitted", () => {
            const s0: AgentPaneState = {
                ...mk(),
                reportedContextWindows: { "m1": 100_000 },
                lastContextModel: "m1",
            };

            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: 10_000, model: "m1" },
                5_000
            );

            expect(res.state.reportedContextWindows).toBe(s0.reportedContextWindows);
        });

        it("does not add null key to reportedContextWindows when window given but model is null", () => {
            const s0 = mk();
            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: 10_000, window: 100_000 },
                5_000
            );

            expect(res.state.reportedContextWindows).toEqual({});
            expect(res.state.context?.window).toBeNull();
        });

        it("emits context-reading-rejected when reading becomes implausible", () => {
            const s0: AgentPaneState = {
                ...mk(),
                context: liveReading(10_000, { model: "m1", window: 100_000 }),
                reportedContextWindows: { m1: 100_000 },
                lastContextModel: "m1",
            };

            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: 150_000, model: "m1" },
                6_000
            );

            expect(res.events).toEqual([
                expect.objectContaining({
                    type: "context-reading-rejected",
                    tokens: 150_000,
                    window: 100_000,
                    reason: "tokens exceed the window",
                }),
            ]);
        });

        it("emits context-window-refuted when accepted prompt exceeds reported window", () => {
            const s0: AgentPaneState = {
                ...mk(),
                reportedContextWindows: { "claude-3-7-sonnet": 200_000 },
            };

            const res = onContextReported(
                s0,
                { type: "ContextReported", tokens: 250_000, model: "claude-3-7-sonnet" },
                7_000
            );

            expect(res.events).toEqual([
                {
                    type: "context-window-refuted",
                    model: "claude-3-7-sonnet",
                    reported: 200_000,
                    tokens: 250_000,
                    window: 1_000_000,
                },
            ]);
            expect(res.state.learnedContextWindows).toEqual({ "claude-3-7-sonnet": 1_000_000 });
        });
    });

    describe("onContextInvalidated", () => {
        it("clears context and sets contextSeedable to false", () => {
            const s0: AgentPaneState = {
                ...mk(),
                context: liveReading(5_000),
                contextSeedable: true,
            };

            const res = onContextInvalidated(s0);
            expect(res.state.context).toBeNull();
            expect(res.state.contextSeedable).toBe(false);
            expect(res.events).toEqual([]);
        });

        it("clears contextSeedable when context is already null", () => {
            const s0: AgentPaneState = {
                ...mk(),
                context: null,
                contextSeedable: true,
            };

            const res = onContextInvalidated(s0);
            expect(res.state.context).toBeNull();
            expect(res.state.contextSeedable).toBe(false);
            expect(res.events).toEqual([]);
        });

        it("returns same state reference when context is null and contextSeedable is already false", () => {
            const s0: AgentPaneState = {
                ...mk(),
                context: null,
                contextSeedable: false,
            };

            const res = onContextInvalidated(s0);
            expect(res.state).toBe(s0);
            expect(res.events).toEqual([]);
        });
    });

    describe("onContextModelSwitched", () => {
        it("returns same state reference when context is null", () => {
            const s0 = mk();
            const res = onContextModelSwitched(s0, {
                type: "ContextModelSwitched",
                model: "claude-3-5-haiku",
            });

            expect(res.state).toBe(s0);
            expect(res.events).toEqual([]);
        });

        it("returns same state reference when switchedTo matches requested model", () => {
            const s0: AgentPaneState = {
                ...mk(),
                context: liveReading(5_000, { switchedTo: "claude-3-5-haiku" }),
            };

            const res = onContextModelSwitched(s0, {
                type: "ContextModelSwitched",
                model: "claude-3-5-haiku",
            });

            expect(res.state).toBe(s0);
            expect(res.events).toEqual([]);
        });

        it("drops window and sets switchedTo when switching to another model", () => {
            const s0: AgentPaneState = {
                ...mk(),
                context: liveReading(5_000, { model: "claude-3-7-sonnet", window: 200_000, windowSource: "reported" }),
            };

            const res = onContextModelSwitched(s0, {
                type: "ContextModelSwitched",
                model: "claude-3-5-haiku",
            });

            expect(res.state.context).toMatchObject({
                tokens: 5_000,
                model: "claude-3-7-sonnet",
                window: null,
                windowSource: null,
                switchedTo: "claude-3-5-haiku",
            });
        });

        it("restores window when switching back to original reading model", () => {
            const s0: AgentPaneState = {
                ...mk(),
                reportedContextWindows: { "claude-3-7-sonnet": 200_000 },
                learnedContextWindows: { "claude-3-7-sonnet": 600_000 },
                context: liveReading(5_000, {
                    model: "claude-3-7-sonnet",
                    window: null,
                    windowSource: null,
                    switchedTo: "claude-3-5-haiku",
                }),
            };

            const res = onContextModelSwitched(s0, {
                type: "ContextModelSwitched",
                model: "claude-3-7-sonnet",
            });

            expect(res.state.context).toMatchObject({
                tokens: 5_000,
                model: "claude-3-7-sonnet",
                window: 600_000,
                windowSource: "learned",
                switchedTo: null,
            });
        });
    });
});
