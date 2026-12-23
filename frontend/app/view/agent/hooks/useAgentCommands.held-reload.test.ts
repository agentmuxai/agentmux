// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A message held in the pane while the agent works is kept by srv, per agent, so a reload of the window brings it
 * back as queued and sends it once. A second `useAgentCommands` on a fresh pane stands for the reloaded page; only
 * the RPC calls are stand-ins, and `kept` plays srv's table.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot } from "solid-js";

type Kept = { message_id: string; text: string; attachments?: unknown[]; resend?: boolean; waiting_ahead?: number };

const hub = vi.hoisted(() => ({
    kept: new Map<string, Kept[]>(),
    agentInput: vi.fn(),
    status: vi.fn(),
    withdraw: vi.fn(),
    takenBack: new Set<string>(),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        AgentHeldMessagesCommand: async (_c: unknown, cmd: { agent_id: string; add?: Kept; remove?: string }) => {
            let rows = hub.kept.get(cmd.agent_id) ?? [];
            if (cmd.add) rows = [...rows, cmd.add];
            if (cmd.remove) {
                rows = rows.filter((r) => r.message_id !== cmd.remove);
                hub.takenBack.add(cmd.remove);
            }
            hub.kept.set(cmd.agent_id, rows);
            return { messages: rows };
        },
        AgentWithdrawCommand: (...args: unknown[]) => hub.withdraw(...args),
        SetMetaCommand: vi.fn().mockResolvedValue(undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/services", () => ({ BlockService: { GetControllerStatus: (id: string) => hub.status(id) } }));

import { useAgentCommands } from "./useAgentCommands";
import { refusedSendOf } from "../failure/refused-send";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { snapshot as paneSnapshot, __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";

const IMAGE = { path: "C:/a/shot.png", name: "shot.png", mime: "image/png", size: 3 } as never;
const blocks: string[] = [];

beforeEach(() => {
    hub.kept.clear();
    hub.takenBack.clear();
    // srv refuses a message that was taken back, by its id.
    hub.agentInput.mockReset().mockImplementation(async (_c: unknown, cmd: { message_id: string }) => {
        if (hub.takenBack.has(cmd.message_id)) throw new Error("message taken back: not sent");
    });
    hub.status.mockReset().mockResolvedValue({ turn_active: true });
    hub.withdraw.mockReset().mockResolvedValue({ withdrawn: true });
});
afterEach(() => {
    for (const id of blocks.splice(0)) unregisterPane(id);
    resetDocSlots();
    resetPaneStateSlots();
});

/** A pane showing `agentId`, mid-turn; its commands as the agent view builds them. */
function pane(blockId: string, agentId = "agent-1") {
    blocks.push(blockId);
    const model: AgentPaneModel = registerPane(blockId, { agentId });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
    const commands = useAgentCommands({
        blockId,
        model,
        block: () => ({ meta: { agentId } }),
        provider: () => undefined,
        documentNodes: () => [],
        log: () => {},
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
    return { commands, pending: () => paneSnapshot(blockId)?.pending ?? [] };
}

const sent = () => hub.agentInput.mock.calls.map((c) => c[1] as { message: string; message_id: string; attachments?: unknown[] });

/** Type mid-turn, then reload: the first page is gone and a fresh one shows the same agent. */
async function typedThenReloaded(run: (p: ReturnType<typeof pane>) => Promise<void>, agentId = "agent-1", text = "after this step") {
    await createRoot(async (dispose) => {
        await pane("block-before").commands.sendMessage(text, /* wasAlreadyWorking */ true, null, [IMAGE]);
        dispose();
    });
    await createRoot(async (dispose) => {
        await run(pane("block-after", agentId));
        dispose();
    });
}

describe("a message held in the pane survives a reload", () => {
    it("comes back as queued with its images, waits mid-turn, and is sent once under its own id", async () => {
        await typedThenReloaded(async ({ commands, pending }) => {
            const id = hub.kept.get("agent-1")![0].message_id;

            await commands.restoreHeldMessages();

            expect(pending()).toMatchObject([{ id, text: "after this step", enqueuedWhileBusy: true, attachments: [IMAGE] }]);
            expect(commands.hasHeldMessages()).toBe(true);
            expect(sent()).toEqual([]);

            await commands.flushHeldMessages();
            await commands.restoreHeldMessages();
            await commands.flushHeldMessages();

            expect(sent()).toMatchObject([{ message: "after this step", message_id: id, attachments: [IMAGE] }]);
        });
    });

    it("keeps a Retry a Retry, so no second copy of it is recorded", async () => {
        await createRoot(async (dispose) => {
            await pane("block-before").commands.sendMessage("again", true, null, [], false, /* resend */ true);
            dispose();
        });
        await createRoot(async (dispose) => {
            const { commands } = pane("block-after");
            await commands.restoreHeldMessages();
            await commands.flushHeldMessages();
            expect(sent()).toMatchObject([{ message: "again", resend: true }]);
            dispose();
        });
    });

    it("is sent at once when the turn ended during the reload", async () => {
        hub.status.mockResolvedValue({ turn_active: false });
        await typedThenReloaded(async ({ commands }) => {
            await commands.restoreHeldMessages();
            expect(sent()).toMatchObject([{ message: "after this step" }]);
        });
    });

    it("shows one srv already holds behind the running turn as waiting, to take back, and does not send it again", async () => {
        // An agent that runs one process per turn: srv queues the message, keeps it and says where it is in the queue.
        await createRoot(async (dispose) => {
            const { commands } = pane("block-before");
            await commands.sendMessage("when this turn ends", true, null, [IMAGE]);
            await commands.flushHeldMessages();
            dispose();
        });
        const [row] = hub.kept.get("agent-1")!;
        expect(row, "the pane leaves the copy of a message srv took to srv").toBeDefined();
        hub.kept.set("agent-1", [{ ...row, waiting_ahead: 0 }]);
        hub.agentInput.mockClear();
        await createRoot(async (dispose) => {
            const { commands, pending } = pane("block-after");
            await commands.restoreHeldMessages();

            expect(pending()).toMatchObject([{ id: row.message_id, flushing: true, waiting: { ahead: 0 } }]);
            expect(commands.hasHeldMessages()).toBe(false);
            expect(await commands.recallLatestQueued()).toEqual({ text: "when this turn ends", attachments: [IMAGE] });
            expect(hub.withdraw).toHaveBeenCalledWith({}, { blockid: "block-after", message_id: row.message_id });
            expect(sent()).toEqual([]);
            dispose();
        });
    });

    it("drops the copy of a send srv refused, so a later reload does not send it", async () => {
        hub.agentInput.mockRejectedValue(new Error("no controller for block"));
        await createRoot(async (dispose) => {
            const { commands } = pane("block-before");
            await commands.sendMessage("refused", true);
            await commands.flushHeldMessages();
            expect(hub.kept.get("agent-1")).toEqual([]);
            dispose();
        });
    });

    it("taken back in one page, is dropped by another page showing the pane rather than shown as sent", async () => {
        await createRoot(async (dispose) => {
            const desktop = pane("block-desktop");
            await desktop.commands.sendMessage("not after all", true, null, [IMAGE]);
            const web = pane("block-web");
            await web.commands.restoreHeldMessages();

            desktop.commands.recallLatestQueued();
            await web.commands.flushHeldMessages();

            expect(web.pending()).toEqual([]);
            expect(web.commands.hasHeldMessages()).toBe(false);
            expect(refusedSendOf("block-web"), "nothing goes back to that page's composer").toBeUndefined();
            dispose();
        });
    });

    it("can still be taken back with ArrowUp, and is then not kept", async () => {
        await typedThenReloaded(async ({ commands }) => {
            await commands.restoreHeldMessages();
            expect(commands.recallLatestQueued()).toEqual({ text: "after this step", attachments: [IMAGE] });
            expect(hub.kept.get("agent-1")).toEqual([]);
        });
    });

    it("belongs to the agent, not the pane", async () => {
        await typedThenReloaded(async ({ commands, pending }) => {
            await commands.restoreHeldMessages();
            expect(pending()).toEqual([]);
        }, "agent-2");
    });

    it("never keeps a message the pane sends for AgentMux", async () => {
        await createRoot(async (dispose) => {
            await pane("block-before").commands.sendMessage("# Session Context", true, null, [], /* system */ true);
            expect(hub.kept.get("agent-1") ?? []).toEqual([]);
            dispose();
        });
    });
});
