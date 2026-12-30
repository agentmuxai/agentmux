// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * useAgentActivitySummary — pins the session-goal-title trigger behavior
 * introduced by docs/specs/SPEC_AMBIENT_PANE_TITLE_OVERALL_GOAL_TRACKING_2026_08_17.md:
 * fires on entering `Submitting` (not turn completion), sends the literal
 * `pendingContent` as `user_message`, and only writes the result if it's
 * still the most recent request when it resolves.
 */

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TurnPhase } from "@/app/store/agent-pane-state/types";
import type { DocumentNode } from "../../../agent-model/types";

const hub = vi.hoisted(() => ({
    activitySummary: vi.fn(),
    updateMeta: vi.fn(),
    /** The block's meta as the hook reads it back; updateMeta writes merge in. */
    meta: {} as Record<string, unknown>,
    mpsHandlers: [] as Array<{ eventType: string; scope?: string; handler: (data: unknown, event: unknown) => void }>,
}));

vi.mock("@/app/store/mps", () => {
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) => {
        hub.mpsHandlers.push({ eventType, scope, handler });
        return () => {
            const idx = hub.mpsHandlers.findIndex((h) => h.handler === handler);
            if (idx >= 0) hub.mpsHandlers.splice(idx, 1);
        };
    };
    return { onMuxEvent };
});

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentActivitySummaryCommand: (...args: unknown[]) => hub.activitySummary(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mos", () => ({ makeORef: (type: string, id: string) => `${type}:${id}` }));
vi.mock("@/app/store/services", () => ({
    ObjectService: { UpdateObjectMeta: (...args: unknown[]) => hub.updateMeta(...args) },
}));
vi.mock("@/app/store/token-usage", () => ({ recordTurn: vi.fn() }));
vi.mock("@/app/store/global", () => ({
    MOS: { getMuxObjectAtom: () => () => ({ meta: hub.meta }) },
}));

import { resetHumanTurns } from "@/app/store/title-schedule";
import { dispatch, fireEvent, paneView, registerPane, unregisterPane } from "@/app/store/agent-pane-state-store";
import { useBlockActivity } from "./useBlockActivity";
import {
    __resetBlockActivityState,
    clearSessionActivityState,
    resetBlockActivityState,
    rollbackAgentActivitySummary,
    TITLE_REQUEST_DELAY_MS,
    useAgentActivitySummary,
} from "./useAgentActivitySummary";

const BLOCK_ID = "b";

beforeEach(() => {
    vi.useFakeTimers();
    __resetBlockActivityState();
    hub.mpsHandlers.length = 0;
    hub.activitySummary.mockReset().mockResolvedValue({ summary: "t", tokens: null });
    hub.meta = {};
    resetHumanTurns(BLOCK_ID);
    hub.updateMeta.mockReset().mockImplementation((_oref: string, patch: Record<string, unknown>) => {
        for (const [k, v] of Object.entries(patch)) {
            if (v === null) delete hub.meta[k];
            else hub.meta[k] = v;
        }
        return Promise.resolve();
    });
});
afterEach(() => {
    vi.clearAllMocks();
    __resetBlockActivityState();
    vi.useRealTimers();
});

function fireControllerStatus(blockId: string, shellprocstatus: string): void {
    const oref = `block:${blockId}`;
    for (const sub of [...hub.mpsHandlers]) {
        if (sub.eventType === "controllerstatus" && (!sub.scope || sub.scope === oref)) {
            sub.handler({ shellprocstatus }, { event: "controllerstatus", data: { shellprocstatus }, scopes: [oref] });
        }
    }
}

function setup(initialPhase: TurnPhase = { kind: "Idle" }, document?: () => DocumentNode[]) {
    let setPhase!: (p: TurnPhase) => void;
    let dispose: () => void = () => {};
    createRoot((d) => {
        dispose = d;
        const [phase, setP] = createSignal<TurnPhase>(initialPhase);
        setPhase = setP;
        useBlockActivity({ blockId: BLOCK_ID });
        useAgentActivitySummary({
            blockId: BLOCK_ID,
            turnPhase: phase,
            getRootWidth: () => 400,
            document,
        });
    });
    return { setPhase, dispose };
}

describe("useAgentActivitySummary — trigger", () => {
    it("sends pendingContent as user_message when leaving Submitting for a started turn", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "new title", tokens: null });
        const { setPhase, dispose } = setup();

        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "invert user input styling" });
        await flush();
        expect(hub.activitySummary).not.toHaveBeenCalled();

        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        await flush();

        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        const [, payload] = hub.activitySummary.mock.calls[0];
        expect(payload.block_id).toBe(BLOCK_ID);
        expect(payload.user_message).toBe("invert user input styling");
        dispose();
    });

    it("never writes the title itself: the backend stores it (ambient/title.rs)", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "new title", tokens: null });
        const { setPhase, dispose } = setup();
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "invert user input styling" });
        for (let i = 0; i < 4; i++) await Promise.resolve();
        const wrote = hub.updateMeta.mock.calls.some(([, patch]) => "term:ambient_summary" in patch);
        expect(wrote).toBe(false);
        dispose();
    });

    it("does not fire at mount even if the initial phase is already Submitting (defer: true)", async () => {
        const { dispose } = setup({ kind: "Submitting", submittedAt: 1, pendingContent: "already in flight" });
        await Promise.resolve();
        await Promise.resolve();

        expect(hub.activitySummary).not.toHaveBeenCalled();
        dispose();
    });

    it.each(["Idle", "Streaming", "Interrupting", "Done", "Disconnected"] as const)(
        "does not fire when the phase transitions to %s",
        async (kind) => {
            const { setPhase, dispose } = setup();
            const phase =
                kind === "Streaming"
                    ? ({ kind, bufferSize: 0, toolsActive: 0, lastEventMs: 0 } as TurnPhase)
                    : kind === "Interrupting"
                      ? ({ kind, reason: "user", sigintSentAt: 0 } as TurnPhase)
                      : kind === "Done"
                        ? ({ kind, outcome: "completed", finishedAt: 0 } as TurnPhase)
                        : kind === "Disconnected"
                          ? ({ kind, lastKind: "Streaming", lastConnectedAt: 0, reason: "stream-unsubscribed" } as TurnPhase)
                          : ({ kind } as TurnPhase);
            setPhase(phase);
            await Promise.resolve();

            expect(hub.activitySummary).not.toHaveBeenCalled();
            dispose();
        },
    );

    it("does NOT fire for a hidden turn (memory reinjection) — reagentx P0, PR #3502", async () => {
        // useAgentActivitySummary used to forward pendingContent
        // unconditionally, regardless of source — for a hidden memory-
        // reinjection turn (memory-reinjection-controller.ts), that meant
        // the full composed message got sent to an ambient LLM call whose
        // result becomes the human-visible pane title, defeating the whole
        // point of "hidden." A hidden turn's own pendingContent is now
        // always a content-free placeholder anyway (defense in depth), but
        // this test pins the actual gate: even if it somehow carried real
        // text, `hidden: true` alone must suppress the call outright.
        const { setPhase, dispose } = setup();

        setPhase({
            kind: "Submitting",
            submittedAt: 1,
            pendingContent: "some text that must never reach an ambient call",
            hidden: true,
        });
        await Promise.resolve();
        await Promise.resolve();

        expect(hub.activitySummary).not.toHaveBeenCalled();
        dispose();
    });

    it("ignores AgentMux's startup message: not a prompt, not a title's input (context delivery §9 C3)", async () => {
        const { setPhase, dispose } = setup();

        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "# Session Context\n## Identity\n- **Name:** Cdtest" });
        await Promise.resolve();
        await Promise.resolve();

        expect(hub.activitySummary).not.toHaveBeenCalled();
        expect(hub.updateMeta).not.toHaveBeenCalled();
        expect(hub.meta["term:last_prompt"]).toBeUndefined();
        dispose();
    });

    it("stores when a message with a goal was sent, and leaves both values alone for a nudge", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        const { setPhase, dispose } = setup();
        const before = Date.now();
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "please fix the login redirect loop" });
        await Promise.resolve();
        await Promise.resolve();
        expect(hub.meta["term:last_prompt"]).toBe("please fix the login redirect loop");
        const at = hub.meta["term:last_prompt_at"] as number;
        expect(at).toBeGreaterThanOrEqual(before);
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        setPhase({ kind: "Idle" } as TurnPhase);
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "yes" });
        await Promise.resolve();
        await Promise.resolve();
        expect(hub.meta["term:last_prompt"]).toBe("please fix the login redirect loop");
        expect(hub.meta["term:last_prompt_at"]).toBe(at);
        dispose();
    });

    it("still fires normally when hidden is explicitly false or omitted", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        const { setPhase, dispose } = setup();

        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "ordinary message", hidden: false });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        await flush();

        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        dispose();
    });

    it("rolls back last_prompt and human_turns when Submitting reverts to Idle on turn start failure", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        const { setPhase, dispose } = setup();

        // First message was sent successfully and streamed
        submit(setPhase, 1, "investigate login race");
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("investigate login race");
        expect(hub.meta["term:human_turns"]).toBe(1);

        // Second message entered Submitting, but failed to start (e.g. agent not running)
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "words for the agent with no project" });
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("words for the agent with no project");

        // TurnStartFailed reverts Submitting directly to Idle
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });
        await flush();

        // Must restore the previous prompt from before the refused send
        expect(hub.meta["term:last_prompt"]).toBe("investigate login race");
        expect(hub.meta["term:human_turns"]).toBe(1);
        dispose();
    });

    it("clears last_prompt when the very first message fails to send", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        const { setPhase, dispose } = setup();

        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "words for the agent with no project" });
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("words for the agent with no project");

        // TurnStartFailed reverts to Idle
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });
        await flush();

        expect(hub.meta["term:last_prompt"]).toBeUndefined();
        expect(hub.meta["term:human_turns"]).toBeUndefined();
        dispose();
    });

    it("does NOT request a title while still Submitting; sends it only when leaving Submitting for a started turn", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "new title", tokens: null });
        const { setPhase, dispose } = setup();

        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "invert user input styling" });
        await flush();
        // While still in Submitting, no ambient title call must be made yet
        expect(hub.activitySummary).not.toHaveBeenCalled();

        // Once promoted to Streaming (turn genuinely started), title call fires
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        await flush();
        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        const [, payload] = hub.activitySummary.mock.calls[0];
        expect(payload.user_message).toBe("invert user input styling");
        dispose();
    });

    it("never requests a title for a message that didn't start (reverted to Idle)", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "new title", tokens: null });
        const { setPhase, dispose } = setup();

        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "refused message" });
        await flush();
        expect(hub.activitySummary).not.toHaveBeenCalled();

        // Refused send reverts to Idle
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });
        await flush();

        expect(hub.activitySummary).not.toHaveBeenCalled();
        dispose();
    });

    it("Submitting, then TurnReset: line stays cleared and does not roll back an old line", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        const { setPhase, dispose } = setup();

        submit(setPhase, 1, "old conversation goal");
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("old conversation goal");

        // Session ends: block meta is cleared (e.g. by useBlockActivity)
        delete hub.meta["term:last_prompt"];
        delete hub.meta["term:last_prompt_at"];
        delete hub.meta["term:human_turns"];

        // Next session enters Submitting, then TurnReset occurs (NOT turn-start-failed)
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "new session prompt" });
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("new session prompt");

        // Session reset clears block meta, and TurnReset transitions to Idle
        delete hub.meta["term:last_prompt"];
        delete hub.meta["term:last_prompt_at"];
        delete hub.meta["term:human_turns"];
        setPhase({ kind: "Idle" });
        await flush();

        // The line must stay cleared and NOT roll back to the old line
        expect(hub.meta["term:last_prompt"]).toBeUndefined();
        dispose();
    });

    it("two quick refusals in a row: the line is the one from before both", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        const { setPhase, dispose } = setup();

        submit(setPhase, 1, "original good prompt");
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("original good prompt");

        // First refusal
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "refused words 1" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        // Second refusal lands quickly before previous writes/settling
        setPhase({ kind: "Submitting", submittedAt: 3, pendingContent: "refused words 2" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        await flush();
        // Must restore the line from before both refusals
        expect(hub.meta["term:last_prompt"]).toBe("original good prompt");
        expect(hub.meta["term:human_turns"]).toBe(1);
        dispose();
    });

    it("delayed write: refused then good at once keeps the good line (rollback cannot land last)", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        // Set up an UpdateObjectMeta stand-in that resolves later and applies patch only then
        const queue: (() => void)[] = [];
        hub.updateMeta.mockImplementation((_oref: string, patch: Record<string, unknown>) => {
            return new Promise<void>((resolve) => {
                queue.push(() => {
                    for (const [k, v] of Object.entries(patch)) {
                        if (v === null) delete hub.meta[k];
                        else hub.meta[k] = v;
                    }
                    resolve();
                });
            });
        });

        const { setPhase, dispose } = setup();
        hub.meta["term:last_prompt"] = "original good prompt";
        hub.meta["term:human_turns"] = 1;

        // Refused message 1
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "refused message 1" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        // Good message 2 sent right at once while write 1 is still in flight
        setPhase({ kind: "Submitting", submittedAt: 3, pendingContent: "subsequent good prompt" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });

        // Flush all delayed writes in order of invocation
        while (queue.length > 0) {
            const next = queue.shift()!;
            next();
            await flush();
        }

        // The good line must stay, not be overwritten by the rollback of message 1
        expect(hub.meta["term:last_prompt"]).toBe("subsequent good prompt");
        expect(hub.meta["term:human_turns"]).toBe(2);
        dispose();
    });

    it("delayed write: two refusals with a real await between them keeps the line from before both", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        const queue: (() => void)[] = [];
        hub.updateMeta.mockImplementation((_oref: string, patch: Record<string, unknown>) => {
            return new Promise<void>((resolve) => {
                queue.push(() => {
                    for (const [k, v] of Object.entries(patch)) {
                        if (v === null) delete hub.meta[k];
                        else hub.meta[k] = v;
                    }
                    resolve();
                });
            });
        });

        const { setPhase, dispose } = setup();
        hub.meta["term:last_prompt"] = "original good prompt";
        hub.meta["term:human_turns"] = 1;

        // Refused message 1
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "refused message 1" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        // Write 1 lands in block meta (now showing the refused words), but rollback 1 is still in flight
        if (queue.length > 0) {
            const next = queue.shift()!;
            next();
        }
        await Promise.resolve();
        await Promise.resolve();
        expect(hub.meta["term:last_prompt"]).toBe("refused message 1");

        // Refused message 2 arrives while rollback 1 is still on its way
        setPhase({ kind: "Submitting", submittedAt: 3, pendingContent: "refused message 2" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        // Flush all delayed writes
        while (queue.length > 0) {
            const next = queue.shift()!;
            next();
            await flush();
        }

        // Must restore the line from before both refusals
        expect(hub.meta["term:last_prompt"]).toBe("original good prompt");
        expect(hub.meta["term:human_turns"]).toBe(1);
        dispose();
    });

    it("delayed write: an accepted turn completes before meta lands, then next turn refused restores accepted turn", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        const queue: (() => void)[] = [];
        hub.updateMeta.mockImplementation((_oref: string, patch: Record<string, unknown>) => {
            return new Promise<void>((resolve) => {
                queue.push(() => {
                    for (const [k, v] of Object.entries(patch)) {
                        if (v === null) delete hub.meta[k];
                        else hub.meta[k] = v;
                    }
                    resolve();
                });
            });
        });

        const { setPhase, dispose } = setup();

        // Turn 1: Accepted turn completes before its metadata RPC returns
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "first accepted prompt" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 100 });
        setPhase({ kind: "Idle" });
        await Promise.resolve();

        // Turn 1's UpdateObjectMeta is still queued in queue[0], NOT yet landed in hub.meta.
        expect(hub.meta["term:last_prompt"]).toBeUndefined();

        // Turn 2: User submits a new message that gets refused
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "refused message" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        // Flush all delayed writes in order
        while (queue.length > 0) {
            const next = queue.shift()!;
            next();
            await flush();
        }

        // Fleet / swarm row must keep the first accepted prompt, NOT be wiped out by stale baseline rollback
        expect(hub.meta["term:last_prompt"]).toBe("first accepted prompt");
        expect(hub.meta["term:human_turns"]).toBe(1);
        dispose();
    });

    it("delayed write: first message refused with rollback held back, second message counts as turn 1 and refusal leaves no count", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        const queue: (() => void)[] = [];
        hub.updateMeta.mockImplementation((_oref: string, patch: Record<string, unknown>) => {
            return new Promise<void>((resolve) => {
                queue.push(() => {
                    for (const [k, v] of Object.entries(patch)) {
                        if (v === null) delete hub.meta[k];
                        else hub.meta[k] = v;
                    }
                    resolve();
                });
            });
        });

        const { setPhase, dispose } = setup();

        // Fresh session: no turn count, no last prompt yet
        expect(hub.meta["term:human_turns"]).toBeUndefined();
        expect(hub.meta["term:last_prompt"]).toBeUndefined();

        // Request A submitted and refused
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "refused A" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        // Write A lands in block meta (showing A's words), but rollback A is still in flight
        if (queue.length > 0) {
            const next = queue.shift()!;
            next();
        }
        await Promise.resolve();
        await Promise.resolve();
        expect(hub.meta["term:last_prompt"]).toBe("refused A");
        expect(hub.meta["term:human_turns"]).toBe(1);

        // Request B submitted while A's rollback is held back (still in queue)
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "message B" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        // Flush all pending writes (A's held-back rollback and B's rollback)
        while (queue.length > 0) {
            const next = queue.shift()!;
            next();
            await flush();
        }

        // Afterwards: no last message and no count remain!
        expect(hub.meta["term:last_prompt"]).toBeUndefined();
        expect(hub.meta["term:human_turns"]).toBeUndefined();
        dispose();
    });

    it("baseline after rollback: request A refused (rollback late), B accepted, C refused restores B", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "t", tokens: null });
        const queue: (() => void)[] = [];
        hub.updateMeta.mockImplementation((_oref: string, patch: Record<string, unknown>) => {
            return new Promise<void>((resolve) => {
                queue.push(() => {
                    for (const [k, v] of Object.entries(patch)) {
                        if (v === null) delete hub.meta[k];
                        else hub.meta[k] = v;
                    }
                    resolve();
                });
            });
        });

        const { setPhase, dispose } = setup();

        // Initial state before A
        hub.meta["term:last_prompt"] = "initial prompt";
        hub.meta["term:human_turns"] = 1;

        // Request A submitted and refused
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "request A" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        // Let A's optimistic write land, but hold A's rollback in queue
        if (queue.length > 0) {
            const aWrite = queue.shift()!;
            aWrite();
        }
        await Promise.resolve();

        // Request B submitted while A's rollback is still in flight (delayed in queue)
        setPhase({ kind: "Submitting", submittedAt: 3, pendingContent: "request B" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 200 });
        setPhase({ kind: "Idle" });
        await Promise.resolve();

        // Now A's delayed rollback arrives late and runs
        while (queue.length > 0) {
            const pending = queue.shift()!;
            pending();
            await flush();
        }

        // Request C submitted and refused
        setPhase({ kind: "Submitting", submittedAt: 4, pendingContent: "request C" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        // Flush all writes (C's write and C's rollback)
        while (queue.length > 0) {
            const next = queue.shift()!;
            next();
            await flush();
        }

        // Afterwards, the baseline must be B's, not A's or C's!
        expect(hub.meta["term:last_prompt"]).toBe("request B");
        expect(hub.meta["term:human_turns"]).toBe(2);
        dispose();
    });

    it("session end: ControllerStatus done in useBlockActivity clears acceptedMeta so new session starts at turn 1", async () => {
        const { setPhase, dispose } = setup();
        hub.meta["term:last_prompt"] = "old session prompt";
        hub.meta["term:human_turns"] = 4;

        // Session 1: 5 turns were completed and accepted
        setPhase({ kind: "Submitting", submittedAt: 5, pendingContent: "session 1 turn 5" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 100 });
        setPhase({ kind: "Idle" });
        await flush();
        expect(hub.meta["term:human_turns"]).toBe(5);

        // Session ends: real ControllerStatus "done" event in useBlockActivity triggers clearActivity
        fireControllerStatus(BLOCK_ID, "done");
        await flush();

        // Session 2 starts: message 1 submitted
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "session 2 turn 1" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        await flush();

        // Must be counted as turn 1, not turn 6
        expect(hub.meta["term:human_turns"]).toBe(1);
        expect(hub.meta["term:last_prompt"]).toBe("session 2 turn 1");

        // If session 2 turn 2 is refused, rollback must restore session 2 turn 1, NOT session 1 prompt
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "refused message" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });
        await flush();

        expect(hub.meta["term:human_turns"]).toBe(1);
        expect(hub.meta["term:last_prompt"]).toBe("session 2 turn 1");

        dispose();
    });

    it("per-turn controller: ControllerStatus done arriving within delay does NOT cancel pending title request", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "title", tokens: null });
        const { setPhase, dispose } = setup();

        // Turn completes quickly under a subprocess / per-turn controller
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "subprocess turn" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 50 });
        setPhase({ kind: "Idle" });
        for (let i = 0; i < 4; i++) await Promise.resolve();

        // Subprocess controller publishes done immediately on process exit (e.g. at 100 ms)
        vi.advanceTimersByTime(100);
        fireControllerStatus(BLOCK_ID, "done");
        for (let i = 0; i < 4; i++) await Promise.resolve();

        expect(hub.activitySummary).not.toHaveBeenCalled();

        // Title request delay finishes at 2000 ms: request must still fire!
        vi.advanceTimersByTime(TITLE_REQUEST_DELAY_MS - 100);
        for (let i = 0; i < 4; i++) await Promise.resolve();

        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        const [, payload] = hub.activitySummary.mock.calls[0];
        expect(payload.user_message).toBe("subprocess turn");
        dispose();
    });

    it("preserves a scheduled title request when a hidden or startup turn arrives within the delay", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "title", tokens: null });
        const { setPhase, dispose } = setup();

        // Turn 1 schedules a title request
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "turn 1 prompt" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        for (let i = 0; i < 4; i++) await Promise.resolve();

        // Within the 2s delay, a hidden turn (memory reinjection) arrives
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "hidden reinjection", hidden: true });
        for (let i = 0; i < 4; i++) await Promise.resolve();

        // A startup message arrives
        setPhase({ kind: "Submitting", submittedAt: 3, pendingContent: "# Session Context\n## Identity\n- **Name:** Test" });
        for (let i = 0; i < 4; i++) await Promise.resolve();

        expect(hub.activitySummary).not.toHaveBeenCalled();

        // When delay elapses, turn 1's title request must fire
        vi.advanceTimersByTime(TITLE_REQUEST_DELAY_MS);
        for (let i = 0; i < 4; i++) await Promise.resolve();

        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        const [, payload] = hub.activitySummary.mock.calls[0];
        expect(payload.user_message).toBe("turn 1 prompt");
        dispose();
    });

    it("delayed write: a submission while rollback is in flight uses the rolled-back count and triggers turn 2 reevaluation", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "New title", tokens: null });
        const queue: (() => void)[] = [];
        hub.updateMeta.mockImplementation((_oref: string, patch: Record<string, unknown>) => {
            return new Promise<void>((resolve) => {
                queue.push(() => {
                    for (const [k, v] of Object.entries(patch)) {
                        if (v === null) delete hub.meta[k];
                        else hub.meta[k] = v;
                    }
                    resolve();
                });
            });
        });

        const { setPhase, dispose } = setup();
        hub.meta["term:ambient_summary"] = "Existing session title";
        hub.meta["term:human_turns"] = 1;
        judgedNow(1);

        // Turn 2 is refused
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "refused message" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        // Optimistic write for refused turn 2 lands in MOS (now showing 2),
        // but its rollback write is still queued and in flight
        if (queue.length > 0) {
            const next = queue.shift()!;
            next();
        }
        await Promise.resolve();
        await Promise.resolve();
        expect(hub.meta["term:human_turns"]).toBe(2);

        // A new good message is submitted while rollback is still in flight
        setPhase({ kind: "Submitting", submittedAt: 3, pendingContent: "good message during rollback" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });

        // Flush all delayed writes in order (the rollback, then the good message's write)
        while (queue.length > 0) {
            const next = queue.shift()!;
            next();
            await flush();
        }

        // The good message should be counted as turn 2, not turn 3
        expect(hub.meta["term:human_turns"]).toBe(2);
        // And because it is turn 2, it must trigger title reevaluation
        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        expect(hub.activitySummary.mock.calls[0][1].turn).toBe(2);
        dispose();
    });

    it("tab switch / remount during Submitting does not drop pending title request", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "new title", tokens: null });
        const [phase, setPhase] = createSignal<TurnPhase>({ kind: "Idle" });

        // First mount
        let dispose1: () => void = () => {};
        createRoot((d) => {
            dispose1 = d;
            useAgentActivitySummary({
                blockId: BLOCK_ID,
                turnPhase: phase,
                getRootWidth: () => 400,
            });
        });

        // User submits message
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "task across tab switch" });
        await flush();

        // User switches tabs (unmounts first instance)
        dispose1();

        // Stream starts while on other tab
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });

        // Second mount (tab switched back)
        let dispose2: () => void = () => {};
        createRoot((d) => {
            dispose2 = d;
            useAgentActivitySummary({
                blockId: BLOCK_ID,
                turnPhase: phase,
                getRootWidth: () => 400,
            });
        });
        await flush();

        // Ambient title request must be sent even though remount occurred
        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        const [, payload] = hub.activitySummary.mock.calls[0];
        expect(payload.user_message).toBe("task across tab switch");

        dispose2();
    });

    it("real reducer: TurnStart followed by FailureObserved then TurnStartFailed restores earlier line", async () => {
        registerPane(BLOCK_ID, "agent-1");
        const view = paneView(BLOCK_ID)!;
        let disposeHook: () => void = () => {};
        createRoot((d) => {
            disposeHook = d;
            useAgentActivitySummary({
                blockId: BLOCK_ID,
                turnPhase: () => view.turnPhase,
                getRootWidth: () => 400,
            });
        });

        dispatch(BLOCK_ID, { type: "InitReady", at: 1 });
        dispatch(BLOCK_ID, { type: "StreamSubscribe", at: 2 });

        // Good turn 1
        dispatch(BLOCK_ID, { type: "TurnStart", at: 3, content: "good task" });
        await flush();
        dispatch(BLOCK_ID, { type: "StreamFlushObserved", addedCount: 1, at: 4 });
        dispatch(BLOCK_ID, { type: "TurnEnd", stats: null });
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("good task");
        expect(hub.meta["term:human_turns"]).toBe(1);

        // Turn 2 refused via surface_refusal: TurnStart -> FailureObserved -> TurnStartFailed
        hub.activitySummary.mockClear();
        dispatch(BLOCK_ID, { type: "TurnStart", at: 6, content: "refused surface words" });
        await flush();
        dispatch(BLOCK_ID, {
            type: "FailureObserved",
            failure: { code: "spawn_failure", title: "Refused", detail: "refusal", retryable: false },
            at: 7,
        });
        await flush();
        // At this point view.turnPhase is Done.errored; ambient title must NOT have been requested for refused words
        expect(hub.activitySummary).not.toHaveBeenCalled();

        dispatch(BLOCK_ID, { type: "TurnStartFailed" });
        await flush();

        expect(hub.meta["term:last_prompt"]).toBe("good task");
        expect(hub.meta["term:human_turns"]).toBe(1);

        disposeHook();
        unregisterPane(BLOCK_ID);
    });

    it("real reducer: TurnStart followed by TurnStartFailed restores earlier line", async () => {
        registerPane(BLOCK_ID, "agent-1");
        const view = paneView(BLOCK_ID)!;
        let disposeHook: () => void = () => {};
        createRoot((d) => {
            disposeHook = d;
            useAgentActivitySummary({
                blockId: BLOCK_ID,
                turnPhase: () => view.turnPhase,
                getRootWidth: () => 400,
            });
        });

        // Stream must be ready before TurnStart can enter Submitting
        dispatch(BLOCK_ID, { type: "InitReady", at: 1 });
        dispatch(BLOCK_ID, { type: "StreamSubscribe", at: 2 });

        // Good turn
        dispatch(BLOCK_ID, { type: "TurnStart", at: 3, content: "good task" });
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("good task");

        // Promote to Streaming then Done so it completes
        dispatch(BLOCK_ID, { type: "StreamFlushObserved", addedCount: 1, at: 4 });
        dispatch(BLOCK_ID, { type: "TurnEnd", stats: null });
        await flush();

        // Refused turn: TurnStart then TurnStartFailed
        dispatch(BLOCK_ID, { type: "TurnStart", at: 6, content: "refused words" });
        await flush();
        dispatch(BLOCK_ID, { type: "TurnStartFailed" });
        await flush();

        expect(hub.meta["term:last_prompt"]).toBe("good task");
        expect(hub.meta["term:human_turns"]).toBe(1);

        disposeHook();
        unregisterPane(BLOCK_ID);
    });

    it("accepted message that errored (Done.errored) without TurnStartFailed discards old baseline on next Submitting", async () => {
        const { setPhase, dispose } = setup();
        hub.meta["term:last_prompt"] = "original prompt";
        hub.meta["term:human_turns"] = 1;

        // Turn 1: Submitting -> Done.errored (e.g. submit timeout or failure before output)
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "accepted prompt that timed out" });
        await flush();
        setPhase({ kind: "Done", outcome: "errored", finishedAt: 3 });
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("accepted prompt that timed out");
        expect(hub.meta["term:human_turns"]).toBe(2);

        // Turn 2: New message submitted. Must NOT keep the baseline from before Turn 1.
        setPhase({ kind: "Submitting", submittedAt: 4, pendingContent: "refused message 2" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });
        await flush();

        // Rollback of Turn 2 must restore Turn 1 ("accepted prompt that timed out"), NOT "original prompt"
        expect(hub.meta["term:last_prompt"]).toBe("accepted prompt that timed out");
        expect(hub.meta["term:human_turns"]).toBe(2);

        dispose();
    });

    it("real reducer: TurnStart followed by StreamFlushObserved, TurnEnd, then TurnStartFailed restores earlier line", async () => {
        registerPane(BLOCK_ID, "agent-1");
        const view = paneView(BLOCK_ID)!;
        let disposeHook: () => void = () => {};
        createRoot((d) => {
            disposeHook = d;
            useAgentActivitySummary({
                blockId: BLOCK_ID,
                turnPhase: () => view.turnPhase,
                getRootWidth: () => 400,
            });
        });

        dispatch(BLOCK_ID, { type: "InitReady", at: 1 });
        dispatch(BLOCK_ID, { type: "StreamSubscribe", at: 2 });

        // Good turn 1
        dispatch(BLOCK_ID, { type: "TurnStart", at: 3, content: "good task" });
        await flush();
        dispatch(BLOCK_ID, { type: "StreamFlushObserved", addedCount: 1, at: 4 });
        dispatch(BLOCK_ID, { type: "TurnEnd", stats: null });
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("good task");
        expect(hub.meta["term:human_turns"]).toBe(1);

        // Turn 2 refused via surface_refusal: TurnStart -> StreamFlushObserved -> TurnEnd -> real await -> TurnStartFailed
        hub.activitySummary.mockClear();
        dispatch(BLOCK_ID, { type: "TurnStart", at: 6, content: "refused surface words" });
        await flush();
        dispatch(BLOCK_ID, { type: "StreamFlushObserved", addedCount: 1, at: 7 });
        dispatch(BLOCK_ID, { type: "TurnEnd", stats: null });

        // Real await between TurnEnd and TurnStartFailed (simulating async send RPC rejection)
        vi.advanceTimersByTime(100);
        await Promise.resolve();
        expect(hub.activitySummary).not.toHaveBeenCalled();

        dispatch(BLOCK_ID, { type: "TurnStartFailed" });
        await flush();

        expect(hub.activitySummary).not.toHaveBeenCalled();
        expect(hub.meta["term:last_prompt"]).toBe("good task");
        expect(hub.meta["term:human_turns"]).toBe(1);

        disposeHook();
        unregisterPane(BLOCK_ID);
    });

    it("rolls back metadata when TurnStartFailed arrives after pane was unmounted", async () => {
        registerPane(BLOCK_ID, "agent-1");
        const view = paneView(BLOCK_ID)!;
        let disposeHook: () => void = () => {};
        createRoot((d) => {
            disposeHook = d;
            useAgentActivitySummary({
                blockId: BLOCK_ID,
                turnPhase: () => view.turnPhase,
                getRootWidth: () => 400,
            });
        });

        dispatch(BLOCK_ID, { type: "InitReady", at: 1 });
        dispatch(BLOCK_ID, { type: "StreamSubscribe", at: 2 });

        hub.meta["term:last_prompt"] = "earlier prompt";
        hub.meta["term:human_turns"] = 1;

        dispatch(BLOCK_ID, { type: "TurnStart", at: 3, content: "refused while unmounted" });
        await flush();
        expect(hub.meta["term:last_prompt"]).toBe("refused while unmounted");

        // Pane unmounts (tab switch) — both the Solid root and pane registration are torn down
        disposeHook();
        unregisterPane(BLOCK_ID);

        // Turn fails after unmount: direct rollback helper restores metadata even when model was disposed
        rollbackAgentActivitySummary(BLOCK_ID);
        await flush();

        expect(hub.meta["term:last_prompt"]).toBe("earlier prompt");
        expect(hub.meta["term:human_turns"]).toBe(1);
    });

    it("short turn: Streaming to ReconcileTurnActive false within delay still sends title request when timer fires", async () => {
        registerPane(BLOCK_ID, "agent-1");
        const view = paneView(BLOCK_ID)!;
        let disposeHook: () => void = () => {};
        createRoot((d) => {
            disposeHook = d;
            useAgentActivitySummary({
                blockId: BLOCK_ID,
                turnPhase: () => view.turnPhase,
                getRootWidth: () => 400,
            });
        });

        dispatch(BLOCK_ID, { type: "InitReady", at: 1 });
        dispatch(BLOCK_ID, { type: "StreamSubscribe", at: 2 });

        dispatch(BLOCK_ID, { type: "TurnStart", at: 3, content: "quick reply turn" });
        dispatch(BLOCK_ID, { type: "StreamFlushObserved", addedCount: 1, at: 4 });
        for (let i = 0; i < 4; i++) await Promise.resolve();

        // Turn ends quickly within 200ms: ReconcileTurnActive with active: false transitions phase to Idle
        vi.advanceTimersByTime(200);
        dispatch(BLOCK_ID, { type: "ReconcileTurnActive", active: false, at: 5 });
        for (let i = 0; i < 4; i++) await Promise.resolve();
        expect(view.turnPhase.kind).toBe("Idle");
        // Title request must NOT be sent yet (only 200ms passed)
        expect(hub.activitySummary).not.toHaveBeenCalled();

        // Advance timer past the 2s delay
        vi.advanceTimersByTime(TITLE_REQUEST_DELAY_MS - 200);
        for (let i = 0; i < 4; i++) await Promise.resolve();

        // Title request was sent even though the turn already settled to Idle!
        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        const [, payload] = hub.activitySummary.mock.calls[0];
        expect(payload.user_message).toBe("quick reply turn");

        disposeHook();
        unregisterPane(BLOCK_ID);
    });

    it("an unmounted pane does not lose its title request or send it twice", async () => {
        registerPane(BLOCK_ID, "agent-1");
        const view = paneView(BLOCK_ID)!;
        let disposeHook: () => void = () => {};
        createRoot((d) => {
            disposeHook = d;
            useAgentActivitySummary({
                blockId: BLOCK_ID,
                turnPhase: () => view.turnPhase,
                getRootWidth: () => 400,
            });
        });

        dispatch(BLOCK_ID, { type: "InitReady", at: 1 });
        dispatch(BLOCK_ID, { type: "StreamSubscribe", at: 2 });

        dispatch(BLOCK_ID, { type: "TurnStart", at: 3, content: "task across remount" });
        dispatch(BLOCK_ID, { type: "StreamFlushObserved", addedCount: 1, at: 4 });

        // Unmount pane before title delay expires
        disposeHook();
        expect(hub.activitySummary).not.toHaveBeenCalled();

        // Remount pane while timer is still in flight
        createRoot((d) => {
            disposeHook = d;
            useAgentActivitySummary({
                blockId: BLOCK_ID,
                turnPhase: () => view.turnPhase,
                getRootWidth: () => 400,
            });
        });

        // Delay expires: request must be sent exactly once, not twice
        await flush();
        expect(hub.activitySummary).toHaveBeenCalledTimes(1);

        disposeHook();
        unregisterPane(BLOCK_ID);
    });
});

const submit = (setPhase: (p: TurnPhase) => void, n: number, text = `message ${n} about the login race`) => {
    setPhase({ kind: "Submitting", submittedAt: n, pendingContent: text });
    setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
    vi.advanceTimersByTime(TITLE_REQUEST_DELAY_MS);
};
/** The title was judged just now, at human turn `turn`: not aged, so only the schedule applies. */
const judgedNow = (turn: number) => {
    hub.meta["term:ambient_summary_at"] = Date.now();
    hub.meta["term:ambient_summary_turn"] = turn;
};
const flush = async () => {
    for (let i = 0; i < 4; i++) await Promise.resolve();
    vi.advanceTimersByTime(TITLE_REQUEST_DELAY_MS);
    for (let i = 0; i < 4; i++) await Promise.resolve();
};

describe("useAgentActivitySummary — schedule (hardening PR 3)", () => {
    it("counts human turns in block meta, so a remount does not restart the count", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "", tokens: null });
        const { setPhase, dispose } = setup();
        submit(setPhase, 1);
        submit(setPhase, 2);
        await flush();
        expect(hub.meta["term:human_turns"]).toBe(2);
        dispose();

        const again = setup();
        submit(again.setPhase, 3);
        await flush();
        expect(hub.meta["term:human_turns"]).toBe(3);
        again.dispose();
    });

    it("asks on every message while there is no title", async () => {
        hub.activitySummary.mockResolvedValue({ summary: "", tokens: null });
        const { setPhase, dispose } = setup();
        for (let n = 1; n <= 4; n++) submit(setPhase, n);
        await flush();
        expect(hub.activitySummary).toHaveBeenCalledTimes(4);
        dispose();
    });

    it("with a title, asks only on turns 2, 5 and 8", async () => {
        hub.meta["term:ambient_summary"] = "Fix the login race";
        judgedNow(1);
        hub.activitySummary.mockResolvedValue({ summary: "", tokens: null });
        const { setPhase, dispose } = setup();
        for (let n = 1; n <= 9; n++) submit(setPhase, n);
        await flush();
        const asked = hub.activitySummary.mock.calls.map(([, payload]) => payload.user_message);
        expect(asked).toEqual([2, 5, 8].map((n) => `message ${n} about the login race`));
        dispose();
    });

    it("counts messages sent before the meta write lands (muxreview P2 on #4238)", async () => {
        // The real write is a server round trip; until it lands the block meta
        // still shows the old count.
        hub.updateMeta.mockImplementation(() => new Promise(() => {}));
        hub.activitySummary.mockResolvedValue({ summary: "", tokens: null });
        hub.meta = { "term:ambient_summary": "Fix the login race" };
        judgedNow(0);
        const { setPhase, dispose } = setup();
        for (let n = 1; n <= 5; n++) submit(setPhase, n);
        await flush();
        const turns = hub.updateMeta.mock.calls.map(([, patch]) => patch["term:human_turns"]);
        expect(turns).toEqual([1, 2, 3, 4, 5]);
        // So the schedule held: turns 2 and 5 asked, the others did not.
        expect(hub.activitySummary).toHaveBeenCalledTimes(2);
        dispose();
    });

    it("a message on an unscheduled turn makes no request, so it can't supersede the scheduled one (#4238)", async () => {
        hub.activitySummary.mockImplementationOnce(() => new Promise(() => {}));
        hub.meta = { "term:ambient_summary": "Fix the login race", "term:human_turns": 4 };
        judgedNow(4);
        const { setPhase, dispose } = setup();
        submit(setPhase, 5); // scheduled: asks
        submit(setPhase, 6); // not scheduled: no request
        await flush();
        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        dispose();
    });

    it("preserves a scheduled title request when the next submission within the delay is unscheduled", async () => {
        hub.activitySummary.mockImplementation(() => Promise.resolve({ summary: "New title", tokens: null }));
        hub.meta = { "term:ambient_summary": "Fix the login race", "term:human_turns": 1 };
        judgedNow(1);
        const { setPhase, dispose } = setup();

        // Turn 2 is scheduled to request a title
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "message 2" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        // Turn 2 finishes quickly before the 2s title delay expires
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 2500 });

        // Turn 3 is submitted immediately (within the 2s delay) and is unscheduled
        setPhase({ kind: "Submitting", submittedAt: 3, pendingContent: "message 3" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });

        vi.advanceTimersByTime(TITLE_REQUEST_DELAY_MS);
        await flush();

        // The scheduled title request from turn 2 must still have fired
        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        expect(hub.activitySummary.mock.calls[0][1].turn).toBe(2);
        dispose();
    });

    it("preserves a scheduled title request when a subsequent unscheduled turn is refused within the delay", async () => {
        hub.activitySummary.mockImplementation(() => Promise.resolve({ summary: "New title", tokens: null }));
        hub.meta = { "term:ambient_summary": "Fix the login race", "term:human_turns": 1 };
        judgedNow(1);
        const { setPhase, dispose } = setup();

        // Turn 2 is scheduled to request a title
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "message 2" });
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 2500 });

        // Turn 3 is submitted immediately (within 2s) and fails to start (refused)
        setPhase({ kind: "Submitting", submittedAt: 3, pendingContent: "message 3 refused" });
        fireEvent(BLOCK_ID, { type: "turn-start-failed" });
        setPhase({ kind: "Idle" });

        vi.advanceTimersByTime(TITLE_REQUEST_DELAY_MS);
        await flush();

        // The scheduled title request from turn 2 must still fire
        expect(hub.activitySummary).toHaveBeenCalledTimes(1);
        expect(hub.activitySummary.mock.calls[0][1].turn).toBe(2);
        dispose();
    });

    it("drops a title request that was never scheduled when the next submission is unscheduled", async () => {
        hub.activitySummary.mockImplementation(() => Promise.resolve({ summary: "New title", tokens: null }));
        hub.meta = { "term:ambient_summary": "Fix the login race", "term:human_turns": 1 };
        judgedNow(1);
        const { setPhase, dispose } = setup();

        // Turn 2 is submitted and would be scheduled for a title request
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "message 2 timed out before starting" });
        // Turn 2 ends as Done.errored (e.g. submit timeout) without starting and without turn-start-failed
        setPhase({ kind: "Done", outcome: "errored", finishedAt: 2500 });
        setPhase({ kind: "Idle" });

        // Turn 3 is submitted and is unscheduled
        setPhase({ kind: "Submitting", submittedAt: 3, pendingContent: "message 3 unscheduled" });
        // Turn 3 starts normally
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });

        vi.advanceTimersByTime(TITLE_REQUEST_DELAY_MS);
        await flush();

        // The unscheduled request from turn 2 must have been dropped; turn 3 makes no request
        expect(hub.activitySummary).not.toHaveBeenCalled();
        dispose();
    });

    it("drops a title request that was never scheduled when the next submission is hidden or startup", async () => {
        hub.activitySummary.mockImplementation(() => Promise.resolve({ summary: "New title", tokens: null }));
        hub.meta = { "term:ambient_summary": "Fix the login race", "term:human_turns": 1 };
        judgedNow(1);
        const { setPhase, dispose } = setup();

        // Turn 2 is submitted and would be scheduled for a title request
        setPhase({ kind: "Submitting", submittedAt: 2, pendingContent: "message 2 timed out before starting" });
        // Turn 2 ends as Done.errored without starting
        setPhase({ kind: "Done", outcome: "errored", finishedAt: 2500 });
        setPhase({ kind: "Idle" });

        // A hidden or startup message is submitted
        setPhase({ kind: "Submitting", submittedAt: 3, pendingContent: "# Agent startup instructions\nRun...", hidden: false });
        // It starts streaming
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });

        vi.advanceTimersByTime(TITLE_REQUEST_DELAY_MS);
        await flush();

        // The never-scheduled request from turn 2 must not be sent
        expect(hub.activitySummary).not.toHaveBeenCalled();
        dispose();
    });
});


describe("useAgentActivitySummary — an old title does not outlive its goal", () => {
    const ask = (turns: number) => {
        hub.activitySummary.mockResolvedValue({ summary: "", tokens: null });
        const { setPhase, dispose } = setup();
        for (let n = 1; n <= turns; n++) submit(setPhase, n);
        return dispose;
    };
    const refreshes = () => hub.activitySummary.mock.calls.map(([, payload]) => [payload.turn, payload.refresh]);

    it("a title judged nine messages ago is judged afresh, with no current title shown", async () => {
        hub.meta["term:ambient_summary"] = "Compare AWS Bedrock and OpenRouter pricing";
        judgedNow(1);
        const dispose = ask(10);
        await flush();
        // 2, 5 and 8 are the schedule's (the model may answer SKIP); 10 is nine messages after turn 1.
        expect(refreshes()).toEqual([
            [2, false],
            [5, false],
            [8, false],
            [10, true],
        ]);
        dispose();
    });

    it("a title judged more than two hours ago is judged afresh at the next message", async () => {
        hub.meta["term:ambient_summary"] = "Compare AWS Bedrock and OpenRouter pricing";
        hub.meta["term:ambient_summary_at"] = Date.now() - 3 * 60 * 60_000;
        hub.meta["term:ambient_summary_turn"] = 0;
        const dispose = ask(1);
        await flush();
        expect(refreshes()).toEqual([[1, true]]);
        dispose();
    });

    it("a title with no stamp (an older build's, or restored) has no known age: judged afresh once", async () => {
        hub.meta["term:ambient_summary"] = "Compare AWS Bedrock and OpenRouter pricing";
        const dispose = ask(1);
        await flush();
        expect(refreshes()).toEqual([[1, true]]);
        dispose();
    });

    it("a compaction marks the title stale: the next message judges it afresh", async () => {
        hub.meta["term:ambient_summary"] = "Fix the login race";
        judgedNow(0);
        hub.meta["term:ambient_summary_at"] = 0; // markTitleStale
        const dispose = ask(1);
        await flush();
        expect(refreshes()).toEqual([[1, true]]);
        dispose();
    });

    it("a status question in the middle of new work carries that work with it", async () => {
        hub.meta["term:ambient_summary"] = "Compare AWS Bedrock and OpenRouter pricing";
        hub.meta["term:ambient_summary_at"] = Date.now() - 4 * 60 * 60_000;
        hub.meta["term:ambient_summary_turn"] = 1;
        hub.meta["term:human_turns"] = 20;
        hub.activitySummary.mockResolvedValue({ summary: "", tokens: null });
        const document = () =>
            [
                { type: "user_message", id: "u1", message: "now fix the Windows resize bug", isStartup: false },
                { type: "markdown", id: "m1", content: "Found it in the child-window lag.", metadata: {} },
            ] as unknown as DocumentNode[];
        const { setPhase, dispose } = setup({ kind: "Idle" }, document);
        submit(setPhase, 21, "whats the status on that?");
        await flush();
        const [, payload] = hub.activitySummary.mock.calls[0];
        expect(payload.user_message).toBe("whats the status on that?");
        expect(payload.activity).toEqual([
            "[user] now fix the Windows resize bug",
            "[assistant] Found it in the child-window lag.",
        ]);
        expect(payload.refresh).toBe(true);
        expect(payload.turn).toBe(21);
        dispose();
    });

    it("sends the turn the title is stamped with, and no activity from a pane without a document", async () => {
        const dispose = ask(1);
        await flush();
        const [, payload] = hub.activitySummary.mock.calls[0];
        expect(payload.turn).toBe(1);
        expect(payload.activity).toBeUndefined();
        dispose();
    });
});
