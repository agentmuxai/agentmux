// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a pane does when the connection to srv closes under a send that was not answered. Nobody knows whether srv took
 * it, so it must not go again by itself, and what is typed after it must still go. The send path, the call and the
 * connection are the real ones; srv is a script at the end of the wire.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    call: (_command: string, _data: unknown): Promise<any> => Promise.resolve(),
    events: new Map<string, (d: any) => void>(),
}));
vi.mock("@/app/store/mps", async (original) => ({
    ...(await original<typeof import("@/app/store/mps")>()),
    onMuxEvent: (type: string, handler: (d: unknown) => void) => {
        hub.events.set(type, handler);
        return () => hub.events.get(type) === handler && hub.events.delete(type);
    },
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (_c: unknown, d: unknown) => hub.call("agentinput", d),
        ControllerInputCommand: (_c: unknown, d: unknown) => hub.call("controllerinput", d),
        AgentMessageStatesCommand: async () => ({ states: [] }),
        AgentWithdrawCommand: (_c: unknown, d: unknown) => hub.call("agentwithdraw", d),
        SetMetaCommand: async () => {},
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { __resetAllSlots as resetDoc } from "@/app/store/agent-document-store";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { __resetAllSlots as resetPane, addEventListener as addPaneEventListener } from "@/app/store/agent-pane-state-store";
import { RpcClient } from "@/app/store/rpc-client";
import { setDefaultRouter } from "@/app/store/rpc-util-base";
import { WSControl } from "@/app/store/ws";
import { rememberAnswerNote, resetRefusedAnswersForTests } from "../failure/refused-answer";
import { isRefusedMessage } from "../failure/refused-message";
import { forgetOwedDocument, owedDocumentOf, refusedSendOf } from "../failure/refused-send";
import { confirmedSend } from "../offline/offline-input";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { useAgentCommands } from "./useAgentCommands";
import { usePendingMessageAcceptance } from "./usePendingMessageAcceptance";

const BLOCK = "connection-lost";
const STARTUP = "# Session Context\n\nwho you are";
let model: AgentPaneModel;
let commands: ReturnType<typeof useAgentCommands>;
let meta: Record<string, unknown> = {};
let dispose = () => {};
let ws: WSControl;
let client: RpcClient;
/** What reached srv, in order. */
let wire: { command: string; reqid: string; data: any }[] = [];
/** Whether srv answers what reaches it. */
let answers = true;

function connect(): void {
    const send = (text: string) => {
        const { message } = JSON.parse(text);
        if (!message?.reqid) return;
        wire.push(message);
        if (answers) queueMicrotask(() => client.recvRpcMessage({ resid: message.reqid }));
    };
    ws.wsConn = { send, close: () => {} } as any;
    ws.noReconnect = true;
    ws.onopen({} as Event);
}
const close = () => ws.onclose({ wasClean: false } as CloseEvent);
const settle = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
const sent = () => wire.filter((m) => m.command === "agentinput").map((m) => m.data.message);
const box = () => getComposerDraft(BLOCK) ?? "";
const listed = () => model.state.pending.map((m) => m.text);
const saysNotConfirmed = () => {
    const row = model.state.failure?.data;
    return !!row && isRefusedMessage(row) && row.refused.unsure;
};

/** The pane as it is shown; again after a tab switch, with nothing of what it listed. */
function mount(): void {
    model = registerPane(BLOCK, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    createRoot((end) => {
        dispose = end;
        usePendingMessageAcceptance({
            blockId: BLOCK, model, pendingMessages: () => model.state.pending, hasNodeId: () => false, addNodeId: () => {},
            queue: { pushNewNode: () => {}, scheduleFlush: () => {} } as any,
        });
        commands = useAgentCommands({
            blockId: BLOCK, model, block: () => ({ meta }), provider: () => undefined, documentNodes: () => [], log: () => {}, setAuthUrl: () => {},
            canRetry: () => false, loginWaiting: () => false, setAuthNotice: () => {}, notifyControllerHealthy: () => {}, forceControllerRefresh: async () => true,
            beginRecoveryFlow: () => {}, endRecoveryFlow: () => {}, isCancelled: () => false, resetCancelled: () => {}, isBackendTurnActive: () => false,
            isBackendTurnConfirmedIdle: () => true, backToPicker: async () => {},
        });
    });
}

beforeEach(() => {
    vi.useFakeTimers();
    wire = [];
    answers = true;
    meta = { agentId: "agent-1" };
    ws = new WSControl("ws://x", "tab", () => {});
    client = new RpcClient("tab:t");
    connect();
    setDefaultRouter({ recvRpcMessage: (message: any) => ws.pushMessage({ wscommand: "rpc", message } as any) } as any);
    hub.call = (command, data) => client.rpcCall(command, data, undefined as any);
    mount();
});
afterEach(() => {
    dispose();
    ws.open = false;
    vi.useRealTimers();
    unregisterPane(BLOCK);
    resetDoc();
    resetPane();
    setComposerDraft(BLOCK, "");
    forgetOwedDocument(BLOCK);
    resetRefusedAnswersForTests();
});

/** A turn runs, "one" was typed meanwhile and is on its way, unanswered. */
async function oneIsOnItsWay(): Promise<void> {
    void commands.sendWithState("a long one");
    await settle();
    void commands.sendWithState("one");
    await settle();
    answers = false;
    void commands.flushHeldMessages();
    await settle();
    expect(sent()).toEqual(["a long one", "one"]);
}
/** The connection closes and comes back. */
async function cut(): Promise<void> {
    close();
    await settle();
    answers = true;
    connect();
    await settle();
}

describe("the connection to srv closes under a send", () => {
    it("shows the message as not confirmed, keeps its words, and sends what is typed after it", async () => {
        await oneIsOnItsWay();
        await cut();
        expect(box()).toBe("one");
        expect(saysNotConfirmed()).toBe(true);
        void commands.sendWithState("two");
        await settle();
        model.dispatchPane({ type: "TurnEnd", stats: null }, "system");
        void commands.flushHeldMessages();
        await settle(3_600_000);
        expect(sent()).toEqual(["a long one", "one", "two"]);
        expect(listed()).not.toContain("one");
    });

    it("sends what was already waiting behind it, once the connection is back", async () => {
        await oneIsOnItsWay();
        void commands.sendWithState("two");
        await settle();
        await cut();
        await settle(3_600_000);
        expect(sent()).toEqual(["a long one", "one", "two"]);
    });

    it("lets Esc stop the turn", async () => {
        await oneIsOnItsWay();
        void commands.sendWithState("two");
        await settle();
        await cut();
        // What waits goes with the first Esc, as ever.
        commands.escapeOnEmptyComposer();
        await settle();
        expect(sent().at(-1)).toBe("two");
        commands.escapeOnEmptyComposer();
        await settle();
        expect(wire.at(-1)?.command).toBe("controllerinput");
    });

    it("gives an idle send back and ends its Working", async () => {
        answers = false;
        void commands.sendWithState("a long prompt");
        await settle();
        await cut();
        await settle(3_600_000);
        expect(sent()).toEqual(["a long prompt"]);
        expect(box()).toBe("a long prompt");
        expect(saysNotConfirmed()).toBe(true);
        expect(listed()).toEqual([]);
        expect(model.state.turnPhase.kind).toBe("Idle");
        // Kept there, a sign-in or the row's Retry would send it.
        expect(refusedSendOf(BLOCK)).toBeUndefined();
    });

    it("takes nothing back when srv has said that the agent has it", async () => {
        await oneIsOnItsWay();
        const { id } = model.state.pending.find((m) => m.text === "one")!;
        hub.events.get("agent-message-accepted")!({ message_id: id });
        await cut();
        expect(box()).toBe("");
        expect(model.state.failure).toBeNull();
    });

    it("leaves one srv has said it queued to the question after the reconnect", async () => {
        await oneIsOnItsWay();
        const { id } = model.state.pending.find((m) => m.text === "one")!;
        hub.events.get("agent-message-queued")!({ message_id: id, ahead: 0 });
        await cut();
        expect(box()).toBe("");
        expect(listed()).toContain("one");
    });

    it("keeps the words however long the send was unanswered before the connection closed", async () => {
        answers = false;
        void commands.sendWithState("a long prompt");
        await settle(10 * 60_000);
        expect(listed()).toEqual(["a long prompt"]);
        await cut();
        expect(box()).toBe("a long prompt");
        expect(saysNotConfirmed()).toBe(true);
        expect(sent()).toEqual(["a long prompt"]);
    });

    describe("when the pane was built anew meanwhile (a tab switch) and lists nothing", () => {
        const sendAndRebuild = async () => {
            answers = false;
            void commands.sendWithState("a long prompt");
            await settle();
            dispose();
            unregisterPane(BLOCK);
            mount();
            expect(listed()).toEqual([]);
        };

        it("says so there, with the words in the box once", async () => {
            await sendAndRebuild();
            await cut();
            await settle(60_000);
            expect(box()).toBe("a long prompt");
            expect(saysNotConfirmed()).toBe(true);
            expect(sent()).toEqual(["a long prompt"]);
        });

        it("takes nothing back when srv has said that the agent has it", async () => {
            await sendAndRebuild();
            hub.events.get("agent-message-accepted")!({ message_id: wire[0].data.message_id });
            await cut();
            expect(box()).toBe("");
            expect(model.state.failure).toBeNull();
        });
    });

    it("puts nothing in the box a second time after ArrowUp took the message back", async () => {
        await oneIsOnItsWay();
        const { id } = model.state.pending.find((m) => m.text === "one")!;
        hub.events.get("agent-message-queued")!({ message_id: id, ahead: 0 });
        const answer = hub.call;
        hub.call = async (command, data) => (command === "agentwithdraw" ? { withdrawn: true } : answer(command, data));
        expect(await commands.recallLatestQueued()).toEqual({ text: "one" });
        await cut();
        expect(box()).toBe("");
        expect(model.state.failure).toBeNull();
    });

    it("offers Retry for a Retry, whose message is in the conversation, and does not press it", async () => {
        answers = false;
        void commands.sendWithState("sent before", [], false, true);
        await settle();
        await cut();
        await settle(3_600_000);
        const row = model.state.failure!.data;
        expect(isRefusedMessage(row) && row.refused).toMatchObject({ unsure: true, retry: true });
        expect(box()).toBe("");
        expect(sent()).toEqual(["sent before"]);
    });

    it("is unknown, not rejected, to what sends by itself (a message held for an outage, the retry of a failed turn)", async () => {
        const deliver = confirmedSend(
            (text) => commands.sendWithState(text),
            (cb) => addPaneEventListener((_block, e) => cb(e as { type: string; id?: string })),
            () => false
        );
        answers = false;
        const outcome = deliver("typed offline", [], undefined, undefined);
        await settle();
        await cut();
        expect(await outcome).toBe("unknown");
        // Its sender keeps the words, and says that it may have gone.
        expect(box()).toBe("");
        expect(sent()).toEqual(["typed offline"]);
    });

    describe("the note of an answer", () => {
        const NOTE = "[AgentMux] The person picked from the options: Apples";

        it("brings its question back when it is cut off, and is not sent again", async () => {
            const show = vi.fn();
            rememberAnswerNote(BLOCK, { toolUseId: "q1", show });
            answers = false;
            void commands.sendWithState(NOTE, [], true, false, "q1");
            await settle();
            await cut();
            await settle(3_600_000);
            expect(show).toHaveBeenCalledExactlyOnceWith(false);
            expect(saysNotConfirmed()).toBe(true);
            expect(box()).toBe("");
            expect(sent()).toEqual([NOTE]);
        });

        it("is listed with its question, for the question srv is asked after a reconnect", async () => {
            answers = false;
            void commands.sendWithState(NOTE, [], true, false, "q1");
            await settle();
            expect(model.state.pending).toMatchObject([{ text: NOTE, answerFor: "q1" }]);
        });
    });

    describe("AgentMux's start-up document", () => {
        const startUpIsCut = async () => {
            answers = false;
            void commands.sendWithState(STARTUP, [], true);
            await settle();
            await cut();
            expect(box()).toBe("");
        };
        it("goes ahead of the next message when the agent has no session, so it never came", async () => {
            await startUpIsCut();
            await commands.sendWithState("hello");
            // Held behind the turn the document began.
            await commands.flushHeldMessages();
            expect(sent()).toEqual([STARTUP, STARTUP, "hello"]);
        });

        it("does not go again once the agent has a session", async () => {
            await startUpIsCut();
            meta = { ...meta, "agent:sessionid": "s1" };
            await commands.sendWithState("hello");
            expect(sent()).toEqual([STARTUP, "hello"]);
            expect(owedDocumentOf(BLOCK)).toBeUndefined();
        });
    });
});
