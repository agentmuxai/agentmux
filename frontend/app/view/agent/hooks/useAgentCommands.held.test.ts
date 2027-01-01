// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A message typed while the agent works is held by the pane until the turn ends. If the agent has gone to another pane by then
 * (Move here), srv puts it in the message box there: it is in one place, whatever answer the send gets.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ agentInput: vi.fn(), handlers: new Map<string, (data: unknown) => void>() }));

vi.mock("@/app/store/mps", async (original) => ({
    ...(await original<typeof import("@/app/store/mps")>()),
    onMuxEvent: (type: string, handler: (data: unknown) => void, scope: string) => {
        hub.handlers.set(`${type} ${scope}`, handler);
        return () => hub.handlers.delete(`${type} ${scope}`);
    },
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AgentInputCommand: (_client: unknown, data: unknown) => hub.agentInput(data), SetMetaCommand: async () => {} },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { forgetRefusedSend, refusedSendOf } from "../failure/refused-send";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { useAgentCommands } from "./useAgentCommands";

const LEFT = "block-left";
let model: AgentPaneModel;
let commands: ReturnType<typeof useAgentCommands>;
let dispose = () => {};

beforeEach(() => {
    vi.useFakeTimers();
    hub.agentInput.mockReset().mockResolvedValue(undefined);
    model = registerPane(LEFT, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    createRoot((end) => {
        dispose = end;
        commands = useAgentCommands({
            blockId: LEFT,
            model,
            block: () => undefined,
            provider: () => undefined,
            documentNodes: () => [],
            log: () => {},
            setAuthUrl: () => {},
            canRetry: () => false,
            loginWaiting: () => false,
            setAuthNotice: () => {},
            notifyControllerHealthy: () => {},
            forceControllerRefresh: async () => true,
            beginRecoveryFlow: () => {},
            endRecoveryFlow: () => {},
            isCancelled: () => false,
            resetCancelled: () => {},
            isBackendTurnActive: () => false,
            isBackendTurnConfirmedIdle: () => true,
            backToPicker: async () => {},
        });
    });
});
afterEach(() => {
    dispose();
    vi.useRealTimers();
    forgetRefusedSend(LEFT);
    setComposerDraft(LEFT, "");
    unregisterPane(LEFT);
    hub.handlers.clear();
    resetDocSlots();
    resetPaneStateSlots();
});

/** A turn runs, and `texts` are typed behind it. */
async function typedBehindATurn(...texts: string[]): Promise<void> {
    await commands.sendWithState("a long one", [], false, false);
    hub.agentInput.mockClear();
    for (const text of texts) await commands.sendWithState(text, [], false, false);
    expect(hub.agentInput).not.toHaveBeenCalled();
}

const sent = () => hub.agentInput.mock.calls.map(([d]) => [d.message, d.held]);
const listed = () => model.state.pending.map((m) => m.text);
/** srv says that `text` is in the message box of the pane the agent went to. */
const wentAlong = (text: string) =>
    hub.handlers.get(`agent-words-returned block:${LEFT}`)?.({ from_block: LEFT, to_block: "block-new", agent_id: "agent-1", in_draft: true, messages: [{ text, files: [], held: false }] });

it("says of a message that it was held, and only of those", async () => {
    await commands.sendWithState("typed while idle", [], false, false);
    expect(sent()).toEqual([["typed while idle", undefined]]);
    hub.agentInput.mockClear();
    await commands.sendWithState("one", [], false, false);
    await commands.sendWithState("two", [], false, false);
    await commands.flushHeldMessages();
    expect(sent()).toEqual([["one", true], ["two", true]]);
});

it("lists a held message until srv has it, and no more once it is in the other pane's box", async () => {
    await typedBehindATurn("one", "two");
    let answer = () => {};
    hub.agentInput.mockImplementationOnce(() => new Promise<void>((r) => (answer = r)));
    const flushed = commands.flushHeldMessages();
    await vi.advanceTimersByTimeAsync(0);
    expect(sent()).toEqual([["one", true]]);
    expect(listed()).toEqual(expect.arrayContaining(["one", "two"]));
    wentAlong("one");
    expect(listed()).not.toContain("one");
    expect(listed()).toContain("two");
    answer();
    await flushed;
    expect(sent()).toEqual([["one", true], ["two", true]]);
    wentAlong("two");
    await vi.advanceTimersByTimeAsync(60_000);
    expect(listed()).not.toContain("two");
    expect([refusedSendOf(LEFT), getComposerDraft(LEFT) || undefined]).toEqual([undefined, undefined]);
});

it("does not keep a message that is in the other pane's box when the answer never came", async () => {
    await typedBehindATurn("one");
    hub.agentInput.mockImplementationOnce(async () => {
        wentAlong("one");
        throw new Error("EC-TIME: timeout waiting for response");
    });
    await commands.flushHeldMessages();
    await vi.advanceTimersByTimeAsync(5_000);
    expect(listed()).not.toContain("one");
    expect([refusedSendOf(LEFT), getComposerDraft(LEFT) || undefined]).toEqual([undefined, undefined]);
});

it.each(["the agent's session is not open yet", "EC-TIME: timeout waiting for response"])("keeps a held message that went nowhere (%s)", async (why) => {
    await typedBehindATurn("one");
    hub.agentInput.mockRejectedValueOnce(new Error(why));
    await commands.flushHeldMessages();
    await vi.advanceTimersByTimeAsync(5_000);
    expect(refusedSendOf(LEFT)?.text ?? getComposerDraft(LEFT)).toBe("one");
});
