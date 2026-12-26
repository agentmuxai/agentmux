// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * ArrowUp takes back a message that srv holds behind the agent's running process, through the real send path: the
 * message is typed while a turn runs, held in the pane, flushed to srv at the next tool call, and srv says it waits
 * (`agent-message-queued`). Only the two RPC calls are stand-ins; the pane's own queue, flush and pending rows are real.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot } from "solid-js";

const hub = vi.hoisted(() => ({
    agentInput: vi.fn(),
    withdraw: vi.fn(),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        AgentWithdrawCommand: (...args: unknown[]) => hub.withdraw(...args),
        SetMetaCommand: vi.fn().mockResolvedValue(undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { useAgentCommands } from "./useAgentCommands";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { snapshot as paneSnapshot, __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";
import { takeHeldMessages } from "../shutdown/return-unsent";

const BLOCK_ID = "block-recall-waiting";

beforeEach(() => {
    hub.agentInput.mockReset().mockResolvedValue(undefined);
    hub.withdraw.mockReset();
});
afterEach(() => {
    unregisterPane(BLOCK_ID);
    resetDocSlots();
    resetPaneStateSlots();
});

function commandsFor(model: AgentPaneModel, log: (tag: string, text: string, level?: string) => void = () => {}) {
    return useAgentCommands({
        blockId: BLOCK_ID,
        model,
        block: () => undefined,
        provider: () => undefined,
        documentNodes: () => [],
        log,
        setAuthUrl: () => {},
        canRetry: () => false,
        loginWaiting: () => false,
        setAuthNotice: () => {},
        notifyControllerHealthy: () => {},
        forceControllerRefresh: async () => false,
        beginRecoveryFlow: () => {},
        endRecoveryFlow: () => {},
        isCancelled: () => false,
        resetCancelled: () => {},
        isBackendTurnActive: () => false,
        isBackendTurnConfirmedIdle: () => false,
        backToPicker: async () => {},
    });
}

/** A pane whose agent is mid-turn. */
function workingPane(): AgentPaneModel {
    const model = registerPane(BLOCK_ID, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
    return model;
}

const pendingIds = () => (paneSnapshot(BLOCK_ID)?.pending ?? []).map((m) => m.id);

/** Type `text` mid-turn, let the pane hand it to srv, and have srv report that it waits (what a container agent's turn does). */
async function typedAndWaiting(model: AgentPaneModel, commands: ReturnType<typeof commandsFor>, text: string, system = false, attachments: { id: string; name: string }[] = []) {
    await commands.sendMessage(text, /* wasAlreadyWorking */ true, null, attachments, system);
    await commands.flushHeldMessages();
    const entry = (paneSnapshot(BLOCK_ID)?.pending ?? []).find((m) => m.text === text)!;
    model.dispatchPane({ type: "PendingMessageWaiting", id: entry.id, ahead: 0 });
    return entry.id;
}

describe("ArrowUp takes back a message srv holds behind the agent's process", () => {
    it("asks srv to withdraw it, drops the waiting row and returns the text once srv has it out of the queue", async () => {
        hub.withdraw.mockResolvedValue({ withdrawn: true });
        const model = workingPane();
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            const id = await typedAndWaiting(model, commands, "take me back");
            expect(commands.hasHeldMessages()).toBe(false); // the pane holds nothing: recallLatestHeld alone finds nothing
            expect(commands.recallLatestHeld()).toBeNull();

            const back = await commands.recallLatestQueued();

            expect(hub.withdraw).toHaveBeenCalledWith({}, { blockid: BLOCK_ID, message_id: id });
            expect(back).toEqual({ text: "take me back" });
            expect(pendingIds()).toEqual([]);
            dispose();
        });
    });

    it("takes back one sent while idle that srv holds behind a command left running", async () => {
        hub.withdraw.mockResolvedValue({ withdrawn: true });
        const model = registerPane(BLOCK_ID, { agentId: "agent-1" });
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            await commands.sendMessage("sent while idle");
            const entry = paneSnapshot(BLOCK_ID)!.pending.find((m) => m.text === "sent while idle")!;
            model.dispatchPane({ type: "PendingMessageWaiting", id: entry.id, ahead: 0 });

            expect(await commands.recallLatestQueued()).toEqual({ text: "sent while idle" });
            expect(pendingIds()).toEqual([]);
            dispose();
        });
    });

    it("returns the message's images with its text", async () => {
        hub.withdraw.mockResolvedValue({ withdrawn: true });
        const model = workingPane();
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            const images = [{ id: "att-1", name: "shot.png" }];
            await typedAndWaiting(model, commands, "look", false, images);

            expect(await commands.recallLatestQueued()).toEqual({ text: "look", attachments: images });
            dispose();
        });
    });

    it("says too late and restores nothing when delivery has already started", async () => {
        hub.withdraw.mockResolvedValue({ withdrawn: false });
        const log = vi.fn();
        const model = workingPane();
        await createRoot(async (dispose) => {
            const commands = commandsFor(model, log);
            const id = await typedAndWaiting(model, commands, "already going");

            expect(await commands.recallLatestQueued()).toBeNull();

            expect(pendingIds()).toEqual([id]);
            expect(log).toHaveBeenCalledWith("send", expect.stringContaining("too late"), "info");
            dispose();
        });
    });

    it("keeps the message and says so when srv cannot be asked", async () => {
        hub.withdraw.mockRejectedValue(new Error("no controller for block"));
        const log = vi.fn();
        const model = workingPane();
        await createRoot(async (dispose) => {
            const commands = commandsFor(model, log);
            const id = await typedAndWaiting(model, commands, "stay put");
            expect(await commands.recallLatestQueued()).toBeNull();
            expect(pendingIds()).toEqual([id]);
            expect(log).toHaveBeenCalledWith("send", expect.stringContaining("could not take the waiting message back"), "warn");
            dispose();
        });
    });

    it("takes back the latest one the person typed, never a message the pane sent for AgentMux", async () => {
        hub.withdraw.mockResolvedValue({ withdrawn: true });
        const model = workingPane();
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            const mine = await typedAndWaiting(model, commands, "mine");
            await typedAndWaiting(model, commands, "# Session Context", /* system */ true);

            expect((await commands.recallLatestQueued())?.text).toBe("mine");

            expect(hub.withdraw).toHaveBeenCalledTimes(1);
            expect(hub.withdraw).toHaveBeenCalledWith({}, { blockid: BLOCK_ID, message_id: mine });
            expect(pendingIds().length).toBe(1); // the system message is still there
            dispose();
        });
    });

    it("answers a message still held in the pane at once, without asking srv", async () => {
        const model = workingPane();
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            await commands.sendMessage("not handed over yet", true);
            expect(commands.hasHeldMessages()).toBe(true);

            const back = commands.recallLatestQueued();

            expect(back).toEqual({ text: "not handed over yet" });
            expect(hub.withdraw).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("answers null when nothing waits, and a second ArrowUp during the call restores nothing so the text is put in once", async () => {
        let answer!: (v: { withdrawn: boolean }) => void;
        hub.withdraw.mockReturnValue(new Promise((resolve) => (answer = resolve)));
        const model = workingPane();
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            expect(commands.recallLatestQueued()).toBeNull();

            await typedAndWaiting(model, commands, "once");
            const first = commands.recallLatestQueued() as Promise<unknown>;
            const second = commands.recallLatestQueued() as Promise<unknown>;
            answer({ withdrawn: true });
            expect(await first).toEqual({ text: "once" });
            expect(await second).toBeNull();
            expect(hub.withdraw).toHaveBeenCalledTimes(1);
            dispose();
        });
    });
});

describe("Shut down takes back what the pane still holds", () => {
    it("hands over the person's held messages in the order typed, and leaves AgentMux's own", async () => {
        const taken = vi.fn();
        const model = workingPane();
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            await commands.sendMessage("first", true, null, [], false);
            await commands.sendMessage("the start-up document", true, null, [], true);
            await commands.sendMessage("second", true, null, [], false);

            taken(takeHeldMessages(BLOCK_ID));

            expect(taken).toHaveBeenCalledWith([{ text: "first" }, { text: "second" }]);
            expect(takeHeldMessages(BLOCK_ID)).toEqual([]);
            dispose();
        });
    });
});
