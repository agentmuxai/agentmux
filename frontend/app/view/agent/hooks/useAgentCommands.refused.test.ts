// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A message srv refuses says why in the pane's failure row, and stays in the composer. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot } from "solid-js";

const hub = vi.hoisted(() => ({ agentInput: vi.fn() }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        SetMetaCommand: async () => {},
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { useAgentCommands } from "./useAgentCommands";
import { forgetRefusedSend } from "../failure/refused-send";
import { raiseFailure } from "../failure/failure-writer";
import { isRefusedMessage } from "../failure/refused-message";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { snapshot as paneSnapshot, __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";
import type { AgentFailure } from "@/types/rpc/AgentFailure";

const BLOCK_ID = "block-refused";

function pane(): AgentPaneModel {
    const model = registerPane(BLOCK_ID, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    return model;
}

/** Type "see this" and send it, then let the wait for srv's own row pass. */
async function send(model: AgentPaneModel): Promise<void> {
    await createRoot(async (dispose) => {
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
        model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
        await commands.sendMessage("see this", false);
        dispose();
    });
    await vi.advanceTimersByTimeAsync(2_000);
}

const shown = () => paneSnapshot(BLOCK_ID)?.failure?.data;

beforeEach(() => {
    vi.useFakeTimers();
    hub.agentInput.mockReset();
});
afterEach(() => {
    vi.useRealTimers();
    forgetRefusedSend(BLOCK_ID);
    setComposerDraft(BLOCK_ID, "");
    unregisterPane(BLOCK_ID);
    resetDocSlots();
    resetPaneStateSlots();
});

// The errors are srv's own texts, as the send returns them.
const KINDS: [string, string, string, boolean][] = [
    [
        "a Google Cloud project whose billing is not confirmed",
        "billing guardrails require owner confirmation; in Settings set agy:vertex:owner_confirmed=true and add this project to agy:vertex:confirmed_project (the project is lanza-madeup-a)",
        "Not sent. Confirm Google Cloud billing for the project lanza-madeup-a in Settings › Advanced, then send again.",
        true,
    ],
    [
        "a message past the monthly cap",
        "the local Vertex estimate would exceed the $150.00 monthly cap (used $149.50, requested $0.75)",
        "Not sent. This could pass the monthly Google Cloud cap of $150.00 ($149.50 used). The cap is in Settings › Advanced.",
        true,
    ],
    [
        "a model with no price on Google Cloud",
        "Vertex spend estimate is unavailable for model claude-x: the Google credit covers Gemini models only, so pick a Gemini model",
        "Not sent. AgentMux can't estimate what claude-x costs on Google Cloud. Pick a Gemini model.",
        false,
    ],
    [
        "spend that could not be recorded",
        "Vertex spend ledger storage is unavailable",
        "Not sent. AgentMux couldn't record the Google Cloud spend. Restart AgentMux, then send again.",
        false,
    ],
    [
        "a launch srv stops in its own words",
        "This agent is set to use Google Cloud (AGY_ADC_AUTH) but names no project, so its spend can't be capped and it was not started. Set GOOGLE_CLOUD_PROJECT in the agent's Environment.",
        "Not sent. This agent is set to use Google Cloud (AGY_ADC_AUTH) but names no project, so its spend can't be capped and it was not started. Set GOOGLE_CLOUD_PROJECT in the agent's Environment.",
        false,
    ],
    [
        "a sign-in being renewed",
        "sign-in is being renewed by another agent on this account, try again shortly",
        "Not sent. Sign-in is being renewed by another agent on this account, try again shortly",
        false,
    ],
    ["a pane whose agent isn't running", "no controller for block 1f0c", "Not sent. The agent isn't running in this pane. Restart the agent, then send again.", false],
    ["/compact before the session opens", "the agent's session is not open yet", "Not sent. The agent is still starting. Send again in a moment.", false],
    ["/compact during a turn", "a turn is running", "Not sent. The agent is busy with a turn. Send again when it ends.", false],
    [
        "no answer from srv",
        "EC-TIME: timeout waiting for response",
        "Not sent. AgentMux didn't answer in time. Check whether the agent has the message before you send it again.",
        false,
    ],
];

describe("a refused message", () => {
    it.each(KINDS)("says why for %s, and stays in the box", async (_kind, error, title, settings) => {
        hub.agentInput.mockRejectedValue(new Error(error));
        await send(pane());
        const failure = shown();
        expect(failure?.title).toBe(title);
        expect(failure && isRefusedMessage(failure) && failure.refused.settings).toBe(settings);
        expect(failure?.detail).toBe("");
        expect(getComposerDraft(BLOCK_ID)).toBe("see this");
    });

    it("keeps an error it does not know behind Details", async () => {
        hub.agentInput.mockRejectedValue(new Error("[acp] stdin not captured for block 1f0c"));
        await send(pane());
        expect(shown()?.title).toBe("Not sent. AgentMux couldn't send your message.");
        expect(shown()?.detail).toBe("[acp] stdin not captured for block 1f0c");
    });

    it("adds no row of its own when srv raised one for this send", async () => {
        const model = pane();
        hub.agentInput.mockImplementation(async () => {
            const srvs = { code: "auth", title: "Not signed in", detail: "", retryable: false } as AgentFailure;
            raiseFailure(model, { source: "live", failure: srvs, at: Date.now() });
            throw new Error("no credentials for google: no google account is linked to this agent.");
        });
        await send(model);
        expect(shown()?.title).toBe("Not signed in");
    });

    it("loses the row with the next message that gets through", async () => {
        const model = pane();
        hub.agentInput.mockRejectedValueOnce(new Error("no controller for block 1f0c")).mockResolvedValue(undefined);
        await send(model);
        expect(shown()).toBeDefined();
        await send(model);
        expect(shown()).toBeUndefined();
    });
});
