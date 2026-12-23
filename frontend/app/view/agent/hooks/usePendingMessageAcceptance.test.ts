// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pins the `onTurnStartFromQueue` wiring added alongside the scroll-follow
 * hardening pass (reagent P2: the queue-drain TurnStart path previously had
 * no test coverage). A queued message that the backend auto-accepts while
 * the pane is idle must both dispatch TurnStart AND re-engage message-list
 * auto-scroll; a queued message accepted mid-turn (steering) must dispatch
 * neither, since TurnStart was already fired by the composer send. See
 * docs/specs/SPEC_WORKING_STATE_AND_SCROLL_FOLLOW_HARDENING_2026_07_27.md §3.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    handlers: new Map<string, (e: unknown) => void>(),
    turnPhase: { kind: "Done", outcome: "completed", finishedAt: 0 } as { kind: string; [k: string]: unknown },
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
vi.mock("@/app/store/agent-pane-state-store", () => ({
    snapshot: (_blockId: string) => ({ turnPhase: hub.turnPhase }),
}));
vi.mock("@/log/render-trail", () => ({ trail: vi.fn() }));
// What srv says it still keeps of the pane's message: null, a pane with no agent to ask about.
const srv = vi.hoisted(() => ({ askKept: vi.fn<(blockId: string, messageId: string) => Promise<unknown> | null>(() => null) }));
vi.mock("./held-kept", () => ({ askKept: srv.askKept }));

import { SETTLE_WITHOUT_EVENT_MS, usePendingMessageAcceptance } from "./usePendingMessageAcceptance";
import type { PendingMessage } from "../../../agent-model/state";

const BLOCK_ID = "b";

const fire = (data: unknown) => {
    const h = hub.handlers.get("agent-message-accepted");
    if (!h) throw new Error("agent-message-accepted handler not registered — onMount did not run");
    h({ data });
};

function setup(pending: PendingMessage[]) {
    const dispatched: unknown[] = [];
    const pushedNodes: unknown[] = [];
    const onTurnStartFromQueue = vi.fn();
    let dispose: () => void = () => {};
    createRoot((d) => {
        dispose = d;
        usePendingMessageAcceptance({
            blockId: BLOCK_ID,
            model: { dispatchPane: (cmd: unknown) => dispatched.push(cmd) } as any,
            pendingMessages: () => pending,
            queue: {
                pushNewNode: (n: unknown) => pushedNodes.push(n),
                scheduleFlush: vi.fn(),
            } as any,
            hasNodeId: () => false,
            addNodeId: () => {},
            onTurnStartFromQueue,
        });
    });
    return { dispatched, pushedNodes, onTurnStartFromQueue, dispose };
}

beforeEach(() => {
    hub.handlers.clear();
});
afterEach(() => {
    vi.clearAllMocks();
});

describe("usePendingMessageAcceptance — onAccepted", () => {
    // The echo ledger may re-key the row from inside onAccepted (its record
    // came first), so the row must already be queued.
    it("reports the accepted row after it is queued", () => {
        const pushedNodes: unknown[] = [];
        const seenQueued: boolean[] = [];
        createRoot((dispose) => {
            usePendingMessageAcceptance({
                blockId: BLOCK_ID,
                model: { dispatchPane: () => {} } as any,
                pendingMessages: () => [{ id: "m1", text: "hello" } as PendingMessage],
                queue: { pushNewNode: (n: unknown) => pushedNodes.push(n), scheduleFlush: vi.fn() } as any,
                hasNodeId: () => false,
                addNodeId: () => {},
                onAccepted: (text, id) => seenQueued.push(text === "hello" && pushedNodes.some((n: any) => n.id === id)),
            });
            fire({ message_id: "m1" });
            dispose();
        });
        expect(seenQueued).toEqual([true]);
    });
});

describe("usePendingMessageAcceptance — agent-message-queued", () => {
    const fireQueued = (data: unknown) => {
        const h = hub.handlers.get("agent-message-queued");
        if (!h) throw new Error("agent-message-queued handler not registered");
        h({ data });
    };

    it("tells the pane the message waits behind the agent's live process, and how many are ahead", () => {
        const { dispatched, dispose } = setup([{ id: "m1", text: "hello" } as PendingMessage]);
        fireQueued({ block_id: BLOCK_ID, message_id: "m1", ahead: 2 });
        expect(dispatched).toEqual([{ type: "PendingMessageWaiting", id: "m1", ahead: 2 }]);
        dispose();
    });

    it("ignores a message the pane is not holding (a jekt, or one already accepted)", () => {
        const { dispatched, dispose } = setup([{ id: "m1", text: "hello" } as PendingMessage]);
        fireQueued({ block_id: BLOCK_ID, message_id: "someone-elses", ahead: 0 });
        expect(dispatched).toEqual([]);
        dispose();
    });
});

describe("usePendingMessageAcceptance — onTurnStartFromQueue", () => {
    it("dispatches TurnStart and re-engages scroll-follow when accepted while idle (Done)", () => {
        hub.turnPhase = { kind: "Done", outcome: "completed", finishedAt: 0 };
        const pending: PendingMessage[] = [{ id: "m1", text: "hello" } as PendingMessage];
        const { dispatched, onTurnStartFromQueue, dispose } = setup(pending);

        fire({ message_id: "m1" });

        expect(dispatched).toContainEqual({ type: "PendingMessageAccepted", id: "m1" });
        expect(dispatched.some((c: any) => c.type === "TurnStart")).toBe(true);
        expect(onTurnStartFromQueue).toHaveBeenCalledTimes(1);
        dispose();
    });

    it("does NOT dispatch TurnStart or re-engage scroll-follow when accepted mid-turn (Streaming)", () => {
        hub.turnPhase = { kind: "Streaming", toolsActive: 0, bufferSize: 0, lastEventMs: 0 };
        const pending: PendingMessage[] = [{ id: "m2", text: "steer" } as PendingMessage];
        const { dispatched, onTurnStartFromQueue, dispose } = setup(pending);

        fire({ message_id: "m2" });

        expect(dispatched.some((c: any) => c.type === "TurnStart")).toBe(false);
        expect(onTurnStartFromQueue).not.toHaveBeenCalled();
        dispose();
    });

    it("takes a message sent again off the queue and adds no second copy to the conversation", () => {
        hub.turnPhase = { kind: "Streaming", toolsActive: 0, bufferSize: 0, lastEventMs: 0 };
        const pending: PendingMessage[] = [
            { id: "again", text: "do the thing", resend: true } as PendingMessage,
            { id: "fresh", text: "something new" } as PendingMessage,
        ];
        const { dispatched, pushedNodes, dispose } = setup(pending);
        fire({ message_id: "again" });
        expect(dispatched.some((c: any) => c.type === "PendingMessageAccepted" && c.id === "again")).toBe(true);
        expect(pushedNodes).toEqual([]);
        fire({ message_id: "fresh" });
        expect(pushedNodes).toHaveLength(1);
        dispose();
    });

    it("ignores an accepted event for an unknown message id", () => {
        hub.turnPhase = { kind: "Done", outcome: "completed", finishedAt: 0 };
        const { dispatched, onTurnStartFromQueue, dispose } = setup([]);

        fire({ message_id: "does-not-exist" });

        expect(dispatched).toEqual([]);
        expect(onTurnStartFromQueue).not.toHaveBeenCalled();
        dispose();
    });
});

describe("usePendingMessageAcceptance — a delivered message whose acceptance event never came", () => {
    // srv publishes the acceptance before it answers the send; the pane stamps `delivered` on that answer. A held
    // message has no expiry, so without this the "Sending" row stays for good when the event is lost.
    beforeEach(() => {
        vi.useFakeTimers();
        hub.turnPhase = { kind: "Streaming", toolsActive: 0, bufferSize: 0, lastEventMs: 0 };
    });
    afterEach(() => {
        vi.useRealTimers();
    });

    /** `setup`, with a pane that takes an accepted entry off its list as the real reducer does. */
    function setupLive(pending: PendingMessage[]) {
        const dispatched: any[] = [];
        const pushedNodes: unknown[] = [];
        let dispose: () => void = () => {};
        createRoot((d) => {
            dispose = d;
            usePendingMessageAcceptance({
                blockId: BLOCK_ID,
                model: {
                    dispatchPane: (cmd: any) => {
                        dispatched.push(cmd);
                        if (cmd.type === "PendingMessageAccepted") {
                            const at = pending.findIndex((m) => m.id === cmd.id);
                            if (at >= 0) pending.splice(at, 1);
                        }
                    },
                } as any,
                pendingMessages: () => pending,
                queue: { pushNewNode: (n: unknown) => pushedNodes.push(n), scheduleFlush: vi.fn() } as any,
                hasNodeId: () => false,
                addNodeId: () => {},
            });
        });
        return { dispatched, pushedNodes, dispose };
    }

    it("settles it as the event would have, once the wait is over", () => {
        const pending = [{ id: "m1", text: "what overhead is there?", delivered: Date.now(), flushing: true } as PendingMessage];
        const { dispatched, pushedNodes, dispose } = setupLive(pending);
        vi.advanceTimersByTime(SETTLE_WITHOUT_EVENT_MS - 1);
        expect(dispatched).toEqual([]);
        vi.advanceTimersByTime(1);
        expect(dispatched).toEqual([{ type: "PendingMessageAccepted", id: "m1" }]);
        expect(pushedNodes).toHaveLength(1);
        dispose();
    });

    it("does not start a turn the agent has already finished", () => {
        hub.turnPhase = { kind: "Done", outcome: "completed", finishedAt: 0 };
        const pending = [{ id: "m1", text: "hello", delivered: Date.now() } as PendingMessage];
        const { dispatched, pushedNodes, dispose } = setupLive(pending);
        vi.advanceTimersByTime(SETTLE_WITHOUT_EVENT_MS);
        expect(dispatched.map((c) => c.type)).toEqual(["PendingMessageAccepted"]);
        expect(pushedNodes).toHaveLength(1);
        dispose();
    });

    it("settles each delivered message from its own delivery time", () => {
        const now = Date.now();
        const pending = [
            { id: "a", text: "first", delivered: now - 10_000 } as PendingMessage,
            { id: "b", text: "second", delivered: now } as PendingMessage,
        ];
        const { dispatched, dispose } = setupLive(pending);
        vi.advanceTimersByTime(5_000);
        expect(dispatched.map((c) => c.id)).toEqual(["a"]);
        vi.advanceTimersByTime(10_000);
        expect(dispatched.map((c) => c.id)).toEqual(["a", "b"]);
        dispose();
    });

    it("draws nothing as sent that srv still keeps: the message is waiting, at its place in the queue", async () => {
        srv.askKept.mockReturnValueOnce(Promise.resolve({ message_id: "m1", waiting_ahead: 1 }));
        const pending = [{ id: "m1", text: "hello", delivered: Date.now(), flushing: true } as PendingMessage];
        const { dispatched, pushedNodes, dispose } = setupLive(pending);
        await vi.advanceTimersByTimeAsync(SETTLE_WITHOUT_EVENT_MS);
        expect(srv.askKept).toHaveBeenLastCalledWith(BLOCK_ID, "m1");
        expect(dispatched).toEqual([{ type: "PendingMessageWaiting", id: "m1", ahead: 1 }]);
        expect(pushedNodes).toEqual([]);
        dispose();
    });

    it("settles it when srv keeps it no longer", async () => {
        srv.askKept.mockReturnValueOnce(Promise.resolve(undefined));
        const pending = [{ id: "m1", text: "hello", delivered: Date.now() } as PendingMessage];
        const { dispatched, pushedNodes, dispose } = setupLive(pending);
        await vi.advanceTimersByTimeAsync(SETTLE_WITHOUT_EVENT_MS);
        expect(dispatched.map((c) => c.type)).toEqual(["PendingMessageAccepted"]);
        expect(pushedNodes).toHaveLength(1);
        dispose();
    });

    it("leaves a message that srv holds behind the agent's process", () => {
        const pending = [{ id: "m1", text: "hello", delivered: Date.now(), waiting: { ahead: 0 } } as PendingMessage];
        const { dispatched, dispose } = setupLive(pending);
        vi.advanceTimersByTime(SETTLE_WITHOUT_EVENT_MS * 4);
        expect(dispatched).toEqual([]);
        dispose();
    });

    it("leaves a message srv has not answered yet", () => {
        const pending = [{ id: "m1", text: "hello", flushing: true } as PendingMessage];
        const { dispatched, dispose } = setupLive(pending);
        vi.advanceTimersByTime(SETTLE_WITHOUT_EVENT_MS * 4);
        expect(dispatched).toEqual([]);
        dispose();
    });

    it("does nothing more when the event came first", () => {
        const pending = [{ id: "m1", text: "hello", delivered: Date.now() } as PendingMessage];
        const { dispatched, pushedNodes, dispose } = setupLive(pending);
        fire({ message_id: "m1" });
        vi.advanceTimersByTime(SETTLE_WITHOUT_EVENT_MS * 2);
        expect(dispatched.filter((c) => c.type === "PendingMessageAccepted")).toHaveLength(1);
        expect(pushedNodes).toHaveLength(1);
        dispose();
    });
});
