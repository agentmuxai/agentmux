// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/**
 * A pane moved to another tab of its window mounts there before the old one is disposed, both under one block id.
 */

import { batch, createRoot } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ agentIds: vi.fn(), agentInput: vi.fn(), draft: vi.fn(), settings: {} as Record<string, unknown>, events: new Set<[string, (data: any) => void]>() }));
vi.mock("@/app/store/mps", async (original) => ({
    ...(await original<typeof import("@/app/store/mps")>()),
    onMuxEvent: (type: string, handler: (data: any) => void) => {
        const sub: [string, (data: any) => void] = [type, handler];
        hub.events.add(sub);
        return () => hub.events.delete(sub);
    },
}));
vi.mock("@/store/config-signals", async (original) => ({
    ...(await original<typeof import("@/store/config-signals")>()),
    settingsAtom: () => hub.settings,
}));
vi.mock("@/app/view/term/termagent", () => ({ handleAgentIdChange: hub.agentIds }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (_client: unknown, data: unknown) => hub.agentInput(data),
        AgentInputDraftCommand: async (_client: unknown, data: { text?: string }) => (await hub.draft(data), { text: data.text ?? null }),
        SetMetaCommand: vi.fn().mockResolvedValue(undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { snapshot as layoutSnapshot } from "@/app/store/agent-pane-layout-store";
import { getPaneModel } from "@/app/store/agent-pane-registration";
import { getBlockTurnPhase } from "@/app/store/agentActivity";
import { WpsEvent } from "@/app/store/mps-events";
import { useAgentCommands } from "./useAgentCommands";
import { usePaneRegistration } from "./usePaneRegistration";
import { registerComposerRestore } from "../composer-restore";
import { beginShutdownLog, endShutdownLog } from "../shutdown/shutdown-log";
import { settleHeldForClose } from "./held-on-leaving";
import { useHeldMessageDelivery } from "./useTurnReconciliation";
import { usePendingMessageAcceptance } from "./usePendingMessageAcceptance";

const BLOCK_ID = "block-moved";

const mounted: Array<() => void> = [];

/** A pane on the block; `gone` disposes it. */
function mount() {
    const pane = createRoot((gone) => ({ gone, ...usePaneRegistration({ blockId: BLOCK_ID, agentId: "agent-one", agentName: () => "Agent One" }) }));
    mounted.push(pane.gone);
    return pane;
}

const startTurn = (pane: ReturnType<typeof mount>) => {
    pane.paneModel.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    pane.paneModel.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    pane.paneModel.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
};

afterEach(() => {
    for (const gone of mounted.splice(0).reverse()) gone();
    hub.agentIds.mockClear();
    hub.agentInput.mockReset();
    hub.draft.mockReset();
    hub.settings = {};
});

describe("a pane moved to another tab, the new one mounted before the old one goes", () => {
    it("leaves the new pane registered everywhere, so it shows what happens next", () => {
        const older = mount();
        const newer = mount();

        older.gone();

        expect(getPaneModel(BLOCK_ID)).toBe(newer.paneModel);
        expect(newer.paneModel.disposed).toBe(false);
        newer.paneModel.dispatchPane({ type: "PendingMessageQueued", id: "m1", text: "after the move", at: Date.now(), enqueuedWhileBusy: true }, "user");
        expect(newer.paneModel.state.pending.map((m) => m.text)).toEqual(["after the move"]);
        expect(layoutSnapshot(BLOCK_ID)).not.toBeNull();
        expect(getBlockTurnPhase(BLOCK_ID)).not.toBeNull();
        expect(hub.agentIds.mock.calls.filter(([, name]) => name === undefined)).toEqual([]);
    });

    it("mounts beside a pane whose agent is working", () => {
        startTurn(mount());

        expect(() => mount()).not.toThrow();
    });

    it("takes everything with it when the block has no newer pane", () => {
        const only = mount();

        only.gone();

        expect(getPaneModel(BLOCK_ID)).toBeNull();
        expect(layoutSnapshot(BLOCK_ID)).toBeNull();
        expect(getBlockTurnPhase(BLOCK_ID)).toBeNull();
        expect(hub.agentIds.mock.calls.at(-1)).toEqual([BLOCK_ID, undefined]);
    });
});

/** What a pane does with a typed message: its commands, and the hook that sends a held one at the turn's next step. */
function composer(pane: ReturnType<typeof mount>) {
    return createRoot((gone) => {
        mounted.push(gone);
        const commands = useAgentCommands({
            blockId: BLOCK_ID,
            model: pane.paneModel,
            block: () => ({ oid: BLOCK_ID, meta: { agentId: "agent-one" } }) as any,
            provider: () => undefined,
            documentNodes: () => [],
            log: () => {},
            canRetry: () => false,
            loginWaiting: () => false,
            showingLaunchActivity: () => true,
        } as any);
        useHeldMessageDelivery({
            blockId: "b1",
            paneModel: pane.paneModel,
            hasHeldMessages: commands.hasHeldMessages,
            flushHeldMessages: commands.flushHeldMessages,
            flushPendingControllerRefresh: commands.flushPendingControllerRefresh,
        });
        return commands;
    });
}

// Typed while the new pane still shows its launch activity, a message is held until the turn's next step, which the pane
// only hears of while it is registered.
describe("a message typed on a moved pane, still loading, while its agent works", () => {
    it("reaches the agent, once", async () => {
        hub.agentInput.mockResolvedValue(undefined);
        const older = mount();
        const newer = mount();
        startTurn(newer); // it read the running turn before the old pane was disposed
        older.gone();
        const commands = composer(newer);

        await commands.sendMessage("typed after the move", /* wasAlreadyWorking */ true, null, []);
        newer.paneModel.dispatchPane({ type: "TurnEnd", stats: null }, "system");
        await new Promise((resolve) => setTimeout(resolve, 0));

        expect(hub.agentInput.mock.calls.map(([data]) => (data as { message: string }).message)).toEqual(["typed after the move"]);
    });
});

describe("a message typed while a tool runs", () => {
    const sent = () => hub.agentInput.mock.calls.map(([data]) => (data as { message: string }).message);

    it("goes once, at the next call, also when that is the same tool and comes with the end of the first", async () => {
        hub.agentInput.mockResolvedValue(undefined);
        const pane = mount();
        startTurn(pane);
        const commands = composer(pane);
        const starts = (id: string) => pane.paneModel.dispatchPane({ type: "ToolStart", name: "Bash", id }, "system");
        starts("t1");

        await commands.sendMessage("typed meanwhile", true, null, []);
        starts("t1"); // its full input, after the placeholder
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(sent()).toEqual([]);

        // As the stream's inbox hands them on. Two calls of one step.
        batch(() => {
            pane.paneModel.dispatchPane({ type: "ToolEnd", id: "t1" }, "system");
            starts("t2");
            starts("t3");
        });
        starts("t4");
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(sent()).toEqual(["typed meanwhile"]);
    });
});

/** A pane as its component mounts it: registered, its commands and what draws a sent message, disposed together. */
function component() {
    return createRoot((gone) => {
        mounted.push(gone);
        const pane = usePaneRegistration({ blockId: BLOCK_ID, agentId: "agent-one", agentName: () => "Agent One" });
        const commands = useAgentCommands({
            blockId: BLOCK_ID,
            model: pane.paneModel,
            block: () => ({ oid: BLOCK_ID, meta: { agentId: "agent-one" } }) as any,
            provider: () => undefined,
            documentNodes: () => [],
            log: () => {},
            canRetry: () => false,
            loginWaiting: () => false,
        } as any);
        const drawn: string[] = [];
        usePendingMessageAcceptance({
            blockId: BLOCK_ID,
            model: pane.paneModel,
            pendingMessages: () => pane.paneModel.state.pending,
            queue: { pushNewNode: (node: any) => drawn.push(node.message), scheduleFlush: () => {} } as any,
            hasNodeId: () => false,
            addNodeId: () => {},
        });
        return { gone, commands, paneModel: pane.paneModel, drawn };
    });
}

/** Queue "held" on a working pane, move the pane, and return what the old one then did. */
async function moveWithOneHeld(beforeGone: () => void = () => {}) {
    const older = component();
    startTurn(older as any);
    await older.commands.sendMessage("held", true, null, []);
    const newer = component();
    beforeGone();
    older.gone();
    await new Promise((resolve) => setTimeout(resolve, 0));
    return { newer, sent: hub.agentInput.mock.calls.map(([data]) => (data as { message: string }).message) };
}

/** srv says the agent has the message. */
const accepted = (messageId: string) => {
    for (const [type, handler] of [...hub.events]) if (type === WpsEvent.AgentMessageAccepted) handler({ message_id: messageId });
};

describe("a message queued on a pane before it moves to another tab", () => {
    it("is drawn in the new pane once the agent has it", async () => {
        hub.agentInput.mockResolvedValue(undefined);
        const { newer } = await moveWithOneHeld();

        accepted((hub.agentInput.mock.calls[0][0] as { message_id: string }).message_id);

        expect(newer.drawn).toEqual(["held"]);
        expect(newer.paneModel.state.pending).toEqual([]);
    });

    it("is drawn there too when srv already held it behind the agent", () => {
        const older = component();
        older.paneModel.dispatchPane({ type: "PendingMessageQueued", id: "m1", text: "behind the agent", at: Date.now(), enqueuedWhileBusy: true }, "user");
        older.paneModel.dispatchPane({ type: "PendingMessageWaiting", id: "m1", ahead: 0 }, "system");
        const newer = component();
        older.gone();

        expect(newer.paneModel.state.pending.map((m) => [m.text, m.waiting?.ahead])).toEqual([["behind the agent", 0]]);
        accepted("m1");

        expect(newer.drawn).toEqual(["behind the agent"]);
        expect(hub.agentInput).not.toHaveBeenCalled();
    });

    it("reaches the agent, once", async () => {
        hub.agentInput.mockResolvedValue(undefined);

        const { newer, sent } = await moveWithOneHeld();

        expect(sent).toEqual(["held"]);
        expect(newer.commands.hasHeldMessages()).toBe(false);
    });

    it("reaches it where agents end with their panes too: this pane only moved", async () => {
        hub.agentInput.mockResolvedValue(undefined);
        hub.settings = { "agents:always_available": false };

        const { sent } = await moveWithOneHeld();

        expect(sent).toEqual(["held"]);
    });

    it("goes into the new pane's box when it can't be sent, not into a draft that box has already read", async () => {
        hub.agentInput.mockRejectedValue(new Error("no controller for block"));
        const box = vi.fn();
        let unregister = () => {};

        const { newer } = await moveWithOneHeld(() => (unregister = registerComposerRestore(BLOCK_ID, box)));
        unregister();

        expect(newer.paneModel.state.pending).toEqual([]); // no row left saying it is still on its way

        expect(box.mock.calls).toEqual([["held"]]);
        expect(hub.draft).not.toHaveBeenCalled();
    });
});

const settled = () => new Promise((resolve) => setTimeout(resolve, 0));
let line = 0;
/** One line of srv's shutdown log for the block. */
const srvSays = (step: string) => {
    const data = { seq: ++line, step, text: step, ...(step === "error" ? { error: "no" } : {}) };
    for (const [type, handler] of [...hub.events]) if (type === WpsEvent.AgentShutdown) handler(data);
};

/** "held" is queued on a working pane, then the agent's close stops its turn. */
async function heldThenStopped(announce: () => void) {
    const pane = component();
    createRoot((gone) => {
        mounted.push(gone);
        useHeldMessageDelivery({
            blockId: "b1",
            paneModel: pane.paneModel,
            hasHeldMessages: pane.commands.hasHeldMessages,
            flushHeldMessages: pane.commands.flushHeldMessages,
            flushPendingControllerRefresh: pane.commands.flushPendingControllerRefresh,
        });
    });
    startTurn(pane as any);
    await pane.commands.sendMessage("held", true, null, []);
    announce();
    pane.paneModel.dispatchPane({ type: "TurnEnd", stats: null }, "system");
    await settled();
    return pane;
}

describe("a message queued on a pane whose agent is being shut down", () => {
    afterEach(() => endShutdownLog(BLOCK_ID));

    it.each([
        ["from this pane", () => beginShutdownLog(BLOCK_ID), false],
        ["from somewhere else", () => srvSays("interrupt"), false],
        ["where agents otherwise keep running", () => srvSays("interrupt"), true],
    ])("goes into the message box, not to the agent: closed %s", async (_, announce, keepsRunning) => {
        hub.agentInput.mockResolvedValue(undefined);
        hub.settings = { "agents:always_available": keepsRunning };

        const pane = await heldThenStopped(announce);
        pane.gone();
        await settled();

        expect(hub.agentInput).not.toHaveBeenCalled();
        expect(hub.draft.mock.calls.at(-1)).toEqual([{ agent_id: "agent-one", text: "held" }]);
    });

    it("is sent after all when the close fails", async () => {
        hub.agentInput.mockResolvedValue(undefined);
        await heldThenStopped(() => srvSays("interrupt"));

        srvSays("error");
        await settled();

        expect(hub.agentInput.mock.calls.map(([data]) => (data as { message: string }).message)).toEqual(["held"]);
    });

    it("is in the box before a window that closes behind the pane is let go", async () => {
        let written = false;
        hub.draft.mockImplementation((data: { text?: string }) => {
            if (data.text === undefined) return;
            return new Promise<void>((resolve) => setTimeout(() => ((written = true), resolve()), 20));
        });
        const pane = await heldThenStopped(() => srvSays("interrupt"));
        pane.gone();

        await settleHeldForClose(false);

        expect(written).toBe(true);
    });
});
