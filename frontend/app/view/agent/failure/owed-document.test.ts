// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom
// A start-up document refused while signed out stays out of the message box. After a sign-in made elsewhere the agent
// gets it once, ahead of the person's words.

import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ agentInput: vi.fn(), restoreToComposer: vi.fn() }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        ControllerInputCommand: vi.fn().mockResolvedValue(undefined),
        SetMetaCommand: vi.fn().mockResolvedValue(undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("../composer-restore", () => ({ restoreToComposer: hub.restoreToComposer }));

import { useAgentCommands, type UseAgentCommands } from "../hooks/useAgentCommands";
import { forgetOwedDocument, forgetRefusedSend, rememberRefusedSend } from "./refused-send";
import { restoreRefusedSend } from "./refused-send-restore";

const BLOCK_ID = "block-owed-document";
const DOC = "# Session Context\n\nyou are agent-1";

function ready(): AgentPaneModel {
    const model = registerPane(BLOCK_ID, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    return model;
}

function withCommands(model: AgentPaneModel, run: (c: UseAgentCommands) => Promise<void>): Promise<void> {
    return createRoot(async (dispose) => {
        const commands = useAgentCommands({
            blockId: BLOCK_ID,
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
        await run(commands);
        dispose();
    });
}

/** Signed out, the start-up document and then a message were refused; signed in elsewhere, the pane gave back. */
async function signedInElsewhere(): Promise<void> {
    rememberRefusedSend(BLOCK_ID, { text: DOC, attachments: [], system: true });
    rememberRefusedSend(BLOCK_ID, { text: "say ok", attachments: [] });
    await restoreRefusedSend(BLOCK_ID);
}

const sent = () => hub.agentInput.mock.calls.map((c) => (c[1].system ? `system: ${c[1].message}` : c[1].message));

/** The person presses Enter, and the turn under way ends so that a message held behind it is delivered. */
async function pressEnter(c: UseAgentCommands, words: string): Promise<void> {
    await c.sendWithState(words);
    if (c.hasHeldMessages()) await c.flushHeldMessages();
}

beforeEach(() => hub.agentInput.mockReset().mockResolvedValue(undefined));
afterEach(() => {
    forgetRefusedSend(BLOCK_ID);
    forgetOwedDocument(BLOCK_ID);
    hub.restoreToComposer.mockClear();
    unregisterPane(BLOCK_ID);
    resetDocSlots();
    resetPaneStateSlots();
});

describe("a start-up document refused while signed out", () => {
    it("goes once, before the person's words, and never into the box", async () => {
        const model = ready();
        await signedInElsewhere();
        expect(hub.restoreToComposer.mock.calls).toEqual([[BLOCK_ID, "say ok"]]);
        expect(hub.agentInput).not.toHaveBeenCalled(); // Nothing goes until Enter.
        await withCommands(model, async (c) => {
            await pressEnter(c, "say ok");
            expect(sent()).toEqual([`system: ${DOC}`, "say ok"]);
            model.dispatchPane({ type: "TurnReset" }, "system");
            await pressEnter(c, "and again");
            expect(sent()).toEqual([`system: ${DOC}`, "say ok", "and again"]);
        });
    });

    it("is kept again when it is refused again", async () => {
        const model = ready();
        await signedInElsewhere();
        await withCommands(model, async (c) => {
            hub.agentInput.mockRejectedValue(new Error("not signed in"));
            await pressEnter(c, "say ok");
            await restoreRefusedSend(BLOCK_ID);
            hub.agentInput.mockReset().mockResolvedValue(undefined);
            model.dispatchPane({ type: "TurnReset" }, "system");
            await pressEnter(c, "say ok");
            expect(sent()).toEqual([`system: ${DOC}`, "say ok"]);
        });
    });

    it("does not go twice once the pane's own sign-in has sent a start-up document", async () => {
        const model = ready();
        await signedInElsewhere();
        await withCommands(model, async (c) => {
            await c.sendWithState(DOC, [], true); // The start-up sequence, run by the pane's button.
            model.dispatchPane({ type: "TurnReset" }, "system");
            await pressEnter(c, "say ok");
            expect(sent()).toEqual([`system: ${DOC}`, "say ok"]);
        });
    });
});
