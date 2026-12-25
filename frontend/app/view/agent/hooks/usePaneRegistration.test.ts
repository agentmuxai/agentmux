// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/**
 * A pane moved to another tab of its window mounts there before the old one is disposed, both under one block id.
 */

import { createRoot } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ agentIds: vi.fn(), agentInput: vi.fn() }));
vi.mock("@/app/view/term/termagent", () => ({ handleAgentIdChange: hub.agentIds }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (_client: unknown, data: unknown) => hub.agentInput(data),
        SetMetaCommand: vi.fn().mockResolvedValue(undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { snapshot as layoutSnapshot } from "@/app/store/agent-pane-layout-store";
import { getPaneModel } from "@/app/store/agent-pane-registration";
import { getBlockTurnPhase } from "@/app/store/agentActivity";
import { useAgentCommands } from "./useAgentCommands";
import { usePaneRegistration } from "./usePaneRegistration";
import { useHeldMessageDelivery } from "./useTurnReconciliation";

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
