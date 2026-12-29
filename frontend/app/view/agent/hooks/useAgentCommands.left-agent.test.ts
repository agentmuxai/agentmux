// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A send that is refused because the person took the agent out of the pane while it was under way. */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ drafts: new Map<string, string>(), agentInput: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (_c: unknown, d: unknown) => hub.agentInput(d),
        AgentInputDraftCommand: async (_c: unknown, d: { agent_id: string; text?: string }) => {
            if (d.text !== undefined) hub.drafts.set(d.agent_id, d.text);
            return { text: hub.drafts.get(d.agent_id) ?? "" };
        },
        SetMetaCommand: async () => {},
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mos", async (original) => ({
    ...(await original<typeof import("@/app/store/mos")>()),
    getMuxObjectAtom: () => () => ({ meta }),
}));

import { __resetAllSlots as resetDoc } from "@/app/store/agent-document-store";
import { registerPane, unregisterPane } from "@/app/store/agent-pane-registration";
import { __resetAllSlots as resetPane } from "@/app/store/agent-pane-state-store";
import { refusedSendOf } from "../failure/refused-send";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { useAgentCommands } from "./useAgentCommands";

const BLOCK = "left-agent";
let meta: Record<string, unknown> = {};
let commands: ReturnType<typeof useAgentCommands>;
let dispose = () => {};

beforeEach(() => {
    vi.useFakeTimers();
    hub.drafts.clear();
    meta = { agentId: "agent-1" };
    const model = registerPane(BLOCK, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    createRoot((end) => {
        dispose = end;
        commands = useAgentCommands({
            blockId: BLOCK, model, block: () => ({ meta }), provider: () => undefined, documentNodes: () => [], log: () => {}, setAuthUrl: () => {},
            canRetry: () => false, loginWaiting: () => false, setAuthNotice: () => {}, notifyControllerHealthy: () => {}, forceControllerRefresh: async () => true,
            beginRecoveryFlow: () => {}, endRecoveryFlow: () => {}, isCancelled: () => false, resetCancelled: () => {}, isBackendTurnActive: () => false,
            isBackendTurnConfirmedIdle: () => true, backToPicker: async () => {},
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

async function refusedAfter(send: () => Promise<void>, change: () => void): Promise<void> {
    let refuse: (e: Error) => void = () => {};
    hub.agentInput.mockReturnValueOnce(new Promise((_r, reject) => (refuse = reject)));
    void send();
    await vi.advanceTimersByTimeAsync(0);
    change();
    refuse(new Error(`no controller for block ${BLOCK}`));
    await vi.advanceTimersByTimeAsync(5_000);
}

it("is the draft of the agent it was typed to, and nothing for the next one to send", async () => {
    await refusedAfter(() => commands.sendWithState("words under way"), () => (meta = { agentId: "agent-2" }));
    expect([...hub.drafts]).toEqual([["agent-1", "words under way"]]);
    expect(refusedSendOf(BLOCK)).toBeUndefined();
    expect(getComposerDraft(BLOCK) ?? "").toBe("");
});

it("is not kept twice when it was a Retry: the conversation holds it", async () => {
    await refusedAfter(() => commands.sendWithState("sent before", [], false, true), () => (meta = {}));
    expect(hub.drafts.size).toBe(0);
});

it("stays out of the box of the agent that has the pane by then, where something is typed", async () => {
    await refusedAfter(
        () => commands.sendWithState("words for the first"),
        () => {
            meta = { agentId: "agent-2" };
            setComposerDraft(BLOCK, "typed to the second");
        }
    );
    expect([...hub.drafts]).toEqual([["agent-1", "words for the first"]]);
    expect(getComposerDraft(BLOCK)).toBe("typed to the second");
});
