// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A message srv holds behind an agent that runs one process per turn, and the connection to srv closes meanwhile. srv
 * publishes what becomes of it once and keeps no copy, so the pane has to ask after the reconnect. The connection, the
 * pane's state and its document are the real ones; srv's answers are mocked.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    handlers: new Map<string, (d: any) => void>(),
    states: vi.fn(),
    agentInput: vi.fn(),
    draftFiles: [] as { id: string; name: string }[],
}));
vi.mock("../shutdown/return-unsent", async (original) => ({
    ...(await original<typeof import("../shutdown/return-unsent")>()),
    draftAgentOf: () => "a",
}));
vi.mock("@/app/store/mps", async (original) => ({
    ...(await original<typeof import("@/app/store/mps")>()),
    onMuxEvent: (type: string, handler: (d: unknown) => void) => {
        hub.handlers.set(type, handler);
        return () => hub.handlers.delete(type);
    },
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentMessageStatesCommand: (_c: unknown, d: unknown) => hub.states(d),
        AgentInputCommand: (...a: unknown[]) => hub.agentInput(...a),
        SetMetaCommand: async () => {},
        AttachmentsInfoCommand: async (_c: unknown, d: { ids: string[] }) => ({ items: d.ids.map((id) => ({ id, bytes: 10, kind: "image" })) }),
        AgentInputDraftCommand: async () => ({ files: hub.draftFiles }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { __resetAllSlots as resetDoc } from "@/app/store/agent-document-store";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { __resetAllSlots as resetPane, addEventListener as addPaneEventListener } from "@/app/store/agent-pane-state-store";
import { WSControl } from "@/app/store/ws";
import { getAttachmentDraft } from "../attachments/attachment-draft";
import { rememberAnswerNote, resetRefusedAnswersForTests } from "../failure/refused-answer";
import { isRefusedMessage } from "../failure/refused-message";
import { followSend } from "../offline/held-sends";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { usePendingMessageAcceptance } from "./usePendingMessageAcceptance";

const BLOCK = "waits-over-a-reconnect";
let model: AgentPaneModel;
let nodes: { id: string; message: string }[] = [];
let dispose = () => {};

beforeEach(() => {
    vi.useFakeTimers();
    hub.states.mockReset();
    hub.agentInput.mockReset();
    getAttachmentDraft(BLOCK).removeAll();
    hub.draftFiles = [];
    nodes = [];
    model = registerPane(BLOCK, { agentId: "a" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
    createRoot((end) => {
        dispose = end;
        usePendingMessageAcceptance({
            blockId: BLOCK,
            model,
            pendingMessages: () => model.state.pending,
            queue: { pushNewNode: (n: any) => nodes.push(n), scheduleFlush: () => {} } as any,
            hasNodeId: () => false,
            addNodeId: () => {},
        });
    });
});
afterEach(() => {
    dispose();
    vi.useRealTimers();
    unregisterPane(BLOCK);
    resetDoc();
    resetPane();
    setComposerDraft(BLOCK, "");
});

/** srv has taken the send and queued it, and has said so. */
function waits(id: string, text: string, ahead: number): void {
    model.dispatchPane({ type: "PendingMessageQueued", id, text, at: Date.now(), enqueuedWhileBusy: true }, "user");
    model.dispatchPane({ type: "PendingMessageDelivered", id, at: Date.now() });
    hub.handlers.get("agent-message-queued")!({ message_id: id, ahead });
}

/** The connection closes and opens again; what srv published in between is lost. The turn has ended meanwhile. */
function reconnect(): void {
    const ws = new WSControl("ws://x", "tab", () => {});
    ws.wsConn = { send: () => {}, close: () => {} } as any;
    ws.noReconnect = true;
    ws.open = true;
    ws.onclose({ wasClean: false } as CloseEvent);
    ws.onopen({} as Event);
    ws.open = false;
    model.dispatchPane({ type: "TurnEnd", stats: null }, "system");
}

const listed = () => model.state.pending.map((m) => [m.id, m.waiting?.ahead]);

describe("a waiting message over a reconnect", () => {
    it("does not say Waiting for good when srv gave it to the agent while the connection was down", async () => {
        waits("m1", "next thing", 0);
        hub.states.mockResolvedValue({ states: [{ kind: "accepted" }] });
        reconnect();
        await vi.advanceTimersByTimeAsync(10 * 60_000);
        expect(hub.states).toHaveBeenCalledExactlyOnceWith({ blockid: BLOCK, message_ids: ["m1"] });
        expect(listed()).toEqual([]);
        expect(nodes.map((n) => n.message)).toEqual(["next thing"]);
        expect(model.state.failure).toBeNull();
    });

    it("stays while srv holds it, with how many are ahead of it now", async () => {
        waits("m1", "first", 0);
        waits("m2", "second", 1);
        hub.states.mockResolvedValue({ states: [{ kind: "accepted" }, { kind: "waiting", ahead: 0 }] });
        reconnect();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(listed()).toEqual([["m2", 0]]);
        hub.handlers.get("agent-message-accepted")!({ message_id: "m2" });
        expect(listed()).toEqual([]);
    });

    it("says it is not confirmed and gives the words back when srv has restarted, and sends nothing", async () => {
        waits("m1", "first words", 0);
        waits("m2", "more words", 1);
        hub.states.mockResolvedValue({ states: [{ kind: "unknown" }, { kind: "unknown" }] });
        reconnect();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(listed()).toEqual([]);
        expect(getComposerDraft(BLOCK)).toBe("first words\n\nmore words");
        const row = model.state.failure!.data;
        expect(isRefusedMessage(row) && row.refused.unsure).toBe(true);
        expect(nodes).toEqual([]);
        expect(hub.agentInput).not.toHaveBeenCalled();
    });

    it("leaves the words with whoever follows the send (a message held for an outage, the retry of a failed turn)", async () => {
        followSend("m1");
        waits("m1", "typed offline", 0);
        const events: string[] = [];
        const stop = addPaneEventListener((_block, e) => events.push(e.type));
        hub.states.mockResolvedValue({ states: [{ kind: "unknown" }] });
        reconnect();
        await vi.advanceTimersByTimeAsync(60_000);
        stop();
        expect(listed()).toEqual([]);
        expect(getComposerDraft(BLOCK) ?? "").toBe("");
        expect(model.state.failure).toBeNull();
        // What offline-input.ts takes for "it may have gone", and does not send again by itself.
        expect(events).toContain("pending-expired");
        expect(events).not.toContain("pending-rejected");
    });

    it("asks again about one that is on its way to the agent, and hears of it", async () => {
        waits("m1", "next thing", 0);
        hub.states.mockResolvedValueOnce({ states: [{ kind: "starting" }] }).mockResolvedValue({ states: [{ kind: "accepted" }] });
        reconnect();
        await vi.advanceTimersByTimeAsync(5_000);
        expect(listed()).toEqual([["m1", 0]]);
        await vi.advanceTimersByTimeAsync(60_000);
        expect(listed()).toEqual([]);
        expect(hub.states).toHaveBeenCalledTimes(2);
    });

    it("asks again when the question fails, and not without end", async () => {
        waits("m1", "next thing", 0);
        hub.states.mockRejectedValue(new Error("EC-TIME: timeout waiting for response"));
        reconnect();
        await vi.advanceTimersByTimeAsync(60 * 60_000);
        expect(listed()).toEqual([["m1", 0]]);
        const asked = hub.states.mock.calls.length;
        expect(asked).toBeGreaterThan(1);
        await vi.advanceTimersByTimeAsync(60 * 60_000);
        expect(hub.states).toHaveBeenCalledTimes(asked);
        hub.states.mockResolvedValue({ states: [{ kind: "accepted" }] });
        reconnect();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(listed()).toEqual([]);
    });

    it("brings the question back when srv has restarted and the message was the note of an answer", async () => {
        const show = vi.fn();
        rememberAnswerNote(BLOCK, { toolUseId: "q1", show });
        const note = { id: "n1", text: "[AgentMux] The person picked from the options: Apples", system: true, answerFor: "q1" };
        model.dispatchPane({ type: "PendingMessageQueued", ...note, at: Date.now(), enqueuedWhileBusy: true }, "user");
        hub.handlers.get("agent-message-queued")!({ message_id: "n1", ahead: 0 });
        hub.states.mockResolvedValue({ states: [{ kind: "unknown" }] });
        reconnect();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(show).toHaveBeenCalledExactlyOnceWith(false);
        expect(getComposerDraft(BLOCK) ?? "").toBe("");
        expect(hub.agentInput).not.toHaveBeenCalled();
        resetRefusedAnswersForTests();
    });

    it.each([
        ["", "next thing"],
        ["next thing", "next thing"],
        ["half a thought", "half a thought\n\nnext thing"],
    ])("takes back once one that srv has put back itself, with %j in the box", async (before, after) => {
        // Its own id: an earlier test leaves "m1" followed.
        waits("r1", "next thing", 0);
        setComposerDraft(BLOCK, before);
        hub.states.mockResolvedValue({ states: [{ kind: "returned" }] });
        reconnect();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(listed()).toEqual([]);
        expect(getComposerDraft(BLOCK)).toBe(after);
        expect(model.state.failure).toBeNull();
        expect(hub.agentInput).not.toHaveBeenCalled();
        expect(hub.states).toHaveBeenCalledTimes(1);
    });

    it("takes nothing back of one that went after the agent to another pane", async () => {
        waits("r5", "look at this", 0);
        hub.states.mockResolvedValue({ states: [{ kind: "moved" }] });
        reconnect();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(listed()).toEqual([]);
        expect(getComposerDraft(BLOCK) ?? "").toBe("");
        expect(model.state.failure).toBeNull();
        expect(hub.states).toHaveBeenCalledTimes(1);
    });

    /** As `waits`, for a message with files. */
    function waitsWithFiles(id: string, text: string, attachments: { id: string; name: string }[]): void {
        model.dispatchPane({ type: "PendingMessageQueued", id, text, attachments, at: Date.now(), enqueuedWhileBusy: true }, "user");
        hub.handlers.get("agent-message-queued")!({ message_id: id, ahead: 0 });
    }
    const returned = async () => {
        hub.states.mockResolvedValue({ states: [{ kind: "returned" }] });
        reconnect();
        await vi.advanceTimersByTimeAsync(60_000);
    };

    it("takes back a short one that is only part of a word in the box", async () => {
        waits("r2", "no", 0);
        setComposerDraft(BLOCK, "not yet");
        await returned();
        expect(getComposerDraft(BLOCK)).toBe("not yet\n\nno");
    });

    it.each([[""], ["look at this"]])("puts the files of one that srv put back into the tray once, with the words %j", async (text) => {
        const file = { id: "f1", name: "a.png" };
        waitsWithFiles("r3", text, [file]);
        setComposerDraft(BLOCK, text);
        await returned();
        expect(getAttachmentDraft(BLOCK).refs()).toEqual([file]);
        expect(getComposerDraft(BLOCK) ?? "").toBe(text);
    });

    it("puts a file that the agent's draft holds too into the tray once", async () => {
        const file = { id: "f1", name: "a.png" };
        const other = { id: "f2", name: "b.png" };
        hub.draftFiles = [file, other];
        waitsWithFiles("r6", "", [file]);
        await returned();
        expect(getAttachmentDraft(BLOCK).refs()).toEqual([file, other]);
    });

    it("adds no file the tray holds already", async () => {
        const file = { id: "f1", name: "a.png" };
        await getAttachmentDraft(BLOCK).restoreRefs([file]);
        waitsWithFiles("r4", "", [file]);
        await returned();
        expect(getAttachmentDraft(BLOCK).refs()).toEqual([file]);
    });

    it("asks nothing when nothing waits", async () => {
        reconnect();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(hub.states).not.toHaveBeenCalled();
    });
});
