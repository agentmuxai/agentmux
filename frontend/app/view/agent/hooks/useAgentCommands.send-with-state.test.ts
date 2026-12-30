// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom
// sendWithState reads what TurnStart would clear before it starts the turn; escapeOnEmptyComposer
// delivers a held message or stops the turn, never both.

import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { __resetAllSlots as resetPaneStateSlots, addEventListener, snapshot as paneSnapshot } from "@/app/store/agent-pane-state-store";
import type { AgentFailure } from "@/types/rpc/AgentFailure";
import type { ProviderDefinition } from "../providers";
import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { raiseFailure } from "../failure/failure-writer";
import { sendsHeld } from "../offline/held-sends";

const hub = vi.hoisted(() => ({
    agentInput: vi.fn(),
    shellExec: vi.fn(),
    controllerInput: vi.fn(),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        ShellExecCommand: (...args: unknown[]) => hub.shellExec(...args),
        ControllerInputCommand: (...args: unknown[]) => hub.controllerInput(...args),
        SetMetaCommand: vi.fn().mockResolvedValue(undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { useAgentCommands, type UseAgentCommands } from "./useAgentCommands";

const BLOCK_ID = "block-send-with-state";
const auth = { code: "auth", title: "Not signed in", detail: "", retryable: true } as AgentFailure;

function ready(): AgentPaneModel {
    const model = registerPane(BLOCK_ID, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    return model;
}

function withCommands(
    model: AgentPaneModel,
    run: (c: UseAgentCommands) => Promise<void>,
    providerId?: string,
    extra: { retrying?: () => boolean } = {},
): Promise<void> {
    return createRoot(async (dispose) => {
        const commands = useAgentCommands({
            blockId: BLOCK_ID,
            model,
            block: () => undefined,
            provider: () => (providerId ? ({ id: providerId } as ProviderDefinition) : undefined),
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
            ...extra,
        });
        await run(commands);
        dispose();
    });
}

beforeEach(() => {
    hub.agentInput.mockReset().mockResolvedValue(undefined);
    hub.shellExec.mockReset().mockResolvedValue({ stdout: "", stderr: "", exit_code: 0 });
    hub.controllerInput.mockReset().mockResolvedValue(undefined);
});
afterEach(() => {
    unregisterPane(BLOCK_ID);
    resetDocSlots();
    resetPaneStateSlots();
});

describe("sendWithState", () => {
    it("starts the turn of an idle agent and sends the message", async () => {
        const model = ready();
        await withCommands(model, async (c) => {
            await c.sendWithState("hello");
            expect(hub.agentInput).toHaveBeenCalledTimes(1);
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).not.toBe("Idle");
        });
    });

    it("tells srv a retry is the same message again, and a fresh send is not", async () => {
        const model = ready();
        await withCommands(model, async (c) => {
            await c.sendWithState("do the thing");
            expect(hub.agentInput.mock.calls[0][1]).not.toHaveProperty("resend");
            model.dispatchPane({ type: "TurnReset" }, "system");
            await c.sendWithState("do the thing", [], false, true);
            expect(hub.agentInput.mock.calls[1][1]).toMatchObject({ message: "do the thing", resend: true });
        });
    });

    it("tells srv which held message a send is, and nothing for any other", async () => {
        const model = ready();
        const stop = addEventListener((_, e) => {
            if (e.type === "pending-queued" && model.state.pending.at(-1)?.text === "held for an outage") sendsHeld(e.id, "held-1");
        });
        await withCommands(model, async (c) => {
            await c.sendWithState("held for an outage");
            model.dispatchPane({ type: "TurnReset" }, "system");
            await c.sendWithState("typed now");
            expect(hub.agentInput.mock.calls[0][1]).toMatchObject({ message: "held for an outage", held_id: "held-1" });
            expect(hub.agentInput.mock.calls[1][1]).not.toHaveProperty("held_id");
        });
        stop();
    });

    it("holds a message sent while a turn runs, without starting another", async () => {
        const model = ready();
        model.dispatchPane({ type: "TurnStart", at: Date.now(), content: "first" }, "user");
        const before = paneSnapshot(BLOCK_ID)?.turnPhase;
        await withCommands(model, async (c) => {
            await c.sendWithState("and another thing");
            expect(c.hasHeldMessages()).toBe(true);
            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(paneSnapshot(BLOCK_ID)?.turnPhase).toEqual(before);
            expect(paneSnapshot(BLOCK_ID)?.pending.at(-1)?.enqueuedWhileBusy).toBe(true);
        });
    });

    it("opens the shell drawer for a !command, so its output is seen", async () => {
        const model = ready();
        await withCommands(model, async (c) => {
            expect(paneSnapshot(BLOCK_ID)?.detailsOpen).toBe(false);
            await c.sendWithState("!echo hi");
            expect(paneSnapshot(BLOCK_ID)?.detailsOpen).toBe(true);
            expect(hub.shellExec).toHaveBeenCalledTimes(1);
            expect(hub.agentInput).not.toHaveBeenCalled();
        });
    });

    it.each([
        ["a value /model doesn't know", "/model nosuchmodel"],
        ["/btw with no question", "/btw", "claude"],
        ["the answer to /runtime", "/runtime"],
    ])("opens the shell drawer for %s, which is written only there", async (_, typed, providerId) => {
        const model = ready();
        await withCommands(model, async (c) => {
            await c.sendWithState(typed);
            expect(paneSnapshot(BLOCK_ID)?.detailsOpen).toBe(true);
            expect(hub.agentInput).not.toHaveBeenCalled();
        }, providerId);
    });

    it("leaves the drawer closed for a command that shows its own result", async () => {
        const model = ready();
        await withCommands(model, async (c) => {
            await c.sendWithState("/help");
            expect(paneSnapshot(BLOCK_ID)?.detailsOpen).toBe(false);
        });
    });

    it("puts the auth failure back when the send was a local command, which TurnStart had cleared", async () => {
        const model = ready();
        raiseFailure(model, { source: "live", failure: auth, at: Date.now() });
        expect(paneSnapshot(BLOCK_ID)?.failure?.data.code).toBe("auth");
        await withCommands(model, async (c) => {
            await c.sendWithState("!echo hi");
            expect(paneSnapshot(BLOCK_ID)?.failure?.data.code).toBe("auth");
        });
    });
});

describe("escapeOnEmptyComposer", () => {
    it("delivers a held message and leaves the turn running", async () => {
        const model = ready();
        model.dispatchPane({ type: "TurnStart", at: Date.now(), content: "first" }, "user");
        await withCommands(model, async (c) => {
            await c.sendWithState("steer");
            expect(c.hasHeldMessages()).toBe(true);
            c.escapeOnEmptyComposer();
            await vi.waitFor(() => expect(hub.agentInput).toHaveBeenCalledTimes(1));
            expect(hub.controllerInput).not.toHaveBeenCalled();
            expect(c.hasHeldMessages()).toBe(false);
        });
    });

    it("stamps a delivered held message with srv's answer, which is what settles it if the acceptance event is lost", async () => {
        const model = ready();
        model.dispatchPane({ type: "TurnStart", at: Date.now(), content: "first" }, "user");
        await withCommands(model, async (c) => {
            await c.sendWithState("steer");
            expect(model.state.pending[0].delivered).toBeUndefined();
            c.escapeOnEmptyComposer();
            await vi.waitFor(() => expect(model.state.pending[0].delivered).toBeGreaterThan(0));
            expect(model.state.pending[0].flushing).toBe(true);
        });
    });

    it("stops a running turn when nothing is held", async () => {
        const model = ready();
        model.dispatchPane({ type: "TurnStart", at: Date.now(), content: "first" }, "user");
        await withCommands(model, async (c) => {
            c.escapeOnEmptyComposer();
            expect(hub.controllerInput).toHaveBeenCalledTimes(1);
            expect(hub.agentInput).not.toHaveBeenCalled();
        });
    });

    it("does nothing on an idle pane", async () => {
        const model = ready();
        await withCommands(model, async (c) => {
            expect(c.escapeOnEmptyComposer()).toBe(false);
            expect(hub.controllerInput).not.toHaveBeenCalled();
        });
    });

    it("stops a busy-retry wait on an idle pane, like Stop retrying", async () => {
        const model = ready();
        await withCommands(
            model,
            async (c) => {
                expect(c.escapeOnEmptyComposer()).toBe(true);
                expect(hub.controllerInput).toHaveBeenCalledTimes(1);
                expect(hub.controllerInput.mock.calls[0][1]).toMatchObject({ blockid: BLOCK_ID, signame: "SIGINT" });
            },
            undefined,
            { retrying: () => true },
        );
    });
});
