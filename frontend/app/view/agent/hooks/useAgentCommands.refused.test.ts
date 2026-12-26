// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A message srv refuses says why in the pane's failure row, and stays in the composer. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot, createSignal } from "solid-js";

const hub = vi.hoisted(() => ({ agentInput: vi.fn() }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        SetMetaCommand: async () => {},
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { useAgentCommands } from "./useAgentCommands";
import { forgetOwedDocument, forgetRefusedSend, refusedSendOf } from "../failure/refused-send";
import { raiseFailure } from "../failure/failure-writer";
import { isRefusedMessage } from "../failure/refused-message";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { snapshot as paneSnapshot, __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";
import type { AgentFailure } from "@/types/rpc/AgentFailure";
import type { DocumentNode } from "../../../agent-model/types";
import { createFailedTurnRecovery, type RetryMark } from "../offline/failed-turn";
import { keyedLock } from "../offline/offline-input";
import { lastAccepted, refusalUnsaid } from "../failure/refusal-rows";
import { workingFromPhase } from "@/app/store/agent-pane-state/types";

const BLOCK_ID = "block-refused";

function pane(): AgentPaneModel {
    const model = registerPane(BLOCK_ID, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    return model;
}

/** Send "see this" (or `text`), then let the wait for srv's own row pass. `busy`: a turn is running, so it is held. */
async function send(model: AgentPaneModel, { busy = false, text = "see this", system = false, resend = false } = {}): Promise<void> {
    await withCommands(model, async (commands) => {
        // As the composer does: `TurnStart` clears the row before srv is asked.
        await commands.sendWithState(text, [], system, resend);
        if (busy) await commands.flushHeldMessages();
    });
    await vi.advanceTimersByTimeAsync(2_000);
}

async function withCommands(model: AgentPaneModel, use: (commands: ReturnType<typeof useAgentCommands>) => Promise<void>): Promise<void> {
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
        await use(commands);
        dispose();
    });
}

const shown = () => paneSnapshot(BLOCK_ID)?.failure?.data;

beforeEach(() => {
    vi.useFakeTimers();
    hub.agentInput.mockReset();
});
afterEach(() => {
    vi.useRealTimers();
    forgetRefusedSend(BLOCK_ID);
    forgetOwedDocument(BLOCK_ID);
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
        "AgentMux didn't answer in time. Check whether the agent has the message before you send it again.",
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
        expect(failure && isRefusedMessage(failure) && failure.refused.retry).toBe(false);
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

    const SIGN_IN = { code: "auth", title: "Not signed in", detail: "", retryable: false } as AgentFailure;
    const LIMIT = { code: "usage_limit", title: "Usage limit reached", detail: "", retryable: false } as AgentFailure;

    // srv raises its gate's row again with every send it refuses (`refused_turn`), so the row and its button stay.
    it.each([SIGN_IN, LIMIT])("keeps srv's $code row through a second refused send", async (srvs) => {
        const model = pane();
        hub.agentInput.mockImplementation(async () => {
            raiseFailure(model, { source: "live", failure: srvs, at: Date.now() });
            throw new Error("refused at the gate");
        });
        await send(model);
        await send(model);
        expect(shown()).toBe(srvs);
        expect(getComposerDraft(BLOCK_ID) ?? "").toBe("");
    });

    it("brings the earlier row back for a session that never opened, and keeps the text in the box", async () => {
        const model = pane();
        raiseFailure(model, { source: "live", failure: LIMIT, at: Date.now() });
        await vi.advanceTimersByTimeAsync(5_000);
        hub.agentInput.mockRejectedValue(new Error("The agent couldn't open a session (see the error above). Fix that, then restart the agent."));
        await send(model);
        expect(shown()).toBe(LIMIT);
        expect(getComposerDraft(BLOCK_ID)).toBe("see this");
    });

    it("says a session never opened when no earlier row is up", async () => {
        hub.agentInput.mockRejectedValue(new Error("Muse Code couldn't open a session (see the error above). Fix that, then restart the agent."));
        await send(pane());
        expect(shown()?.title).toBe("Not sent. Muse Code couldn't open a session (see the error above). Fix that, then restart the agent.");
    });

    it("replaces an earlier row that does not explain this refusal", async () => {
        const model = pane();
        raiseFailure(model, { source: "live", failure: LIMIT, at: Date.now() });
        await vi.advanceTimersByTimeAsync(5_000);
        hub.agentInput.mockRejectedValue(new Error("no controller for block 1f0c"));
        await send(model);
        expect(shown()?.title).toBe("Not sent. The agent isn't running in this pane. Restart the agent, then send again.");
    });

    // A held message goes out with no `TurnStart`, so a row the running turn put up is still there.
    it("leaves a running turn's row up for a held message, which stays kept behind it", async () => {
        const model = pane();
        model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
        raiseFailure(model, { source: "live", failure: LIMIT, at: Date.now(), endsTurn: false });
        await vi.advanceTimersByTimeAsync(5_000);
        hub.agentInput.mockRejectedValue(new Error("no controller for block 1f0c"));
        await send(model, { busy: true });
        expect(hub.agentInput).toHaveBeenCalledOnce();
        expect(shown()).toBe(LIMIT);
        expect(refusedSendOf(BLOCK_ID)?.text).toBe("see this");
    });

    // What a failed turn's held Retry is dropped on.
    it("records the person's message srv took, and neither the pane's own nor a refused one", async () => {
        const model = pane();
        hub.agentInput.mockResolvedValue(undefined);
        await send(model, { text: "taken" });
        const taken = lastAccepted(BLOCK_ID);
        expect(taken?.text).toBe("taken");
        await send(model, { text: "the pane's own", system: true });
        hub.agentInput.mockRejectedValue(new Error("a turn is running"));
        await send(model, { text: "refused" });
        expect(lastAccepted(BLOCK_ID)).toBe(taken);
    });

    const STARTUP = "# Session Context\n\nWho you are.";
    const sent = () => hub.agentInput.mock.calls.map(([, m]) => [m.message, !!m.system]);

    // AgentMux's own document is neither shown nor put in the box, so the pane's row must not be what it waits on.
    it("sends a refused start-up document ahead of the next message", async () => {
        const model = pane();
        hub.agentInput.mockRejectedValueOnce(new Error(KINDS[0][1])).mockResolvedValue(undefined);
        await send(model, { text: STARTUP, system: true });
        expect(getComposerDraft(BLOCK_ID) ?? "").toBe("");
        await send(model);
        expect(sent()).toEqual([[STARTUP, true], [STARTUP, true], ["see this", false]]);
    });

    it("keeps a refused start-up document behind srv's row, whose Retry sends it", async () => {
        const model = pane();
        hub.agentInput.mockImplementation(async () => {
            raiseFailure(model, { source: "live", failure: SIGN_IN, at: Date.now() });
            throw new Error("refused at the gate");
        });
        await send(model, { text: STARTUP, system: true });
        expect(refusedSendOf(BLOCK_ID)?.text).toBe(STARTUP);
    });

    // The message of a refused Retry is still in the conversation, so there is nothing to type again.
    it("offers Retry again for a refused Retry", async () => {
        hub.agentInput.mockRejectedValue(new Error("no controller for block 1f0c"));
        await send(pane(), { resend: true });
        const failure = shown();
        expect(failure && isRefusedMessage(failure) && failure.refused.retry).toBe(true);
        expect(getComposerDraft(BLOCK_ID) ?? "").toBe("");
    });

    // A network failure whose retry was refused comes back at once, dated as it first happened (offline/failed-turn.ts).
    it("leaves a network row that came back after the send, with the message kept for its Retry", async () => {
        const model = pane();
        const network = { code: "network", title: "Can't reach the API", detail: "", retryable: true } as AgentFailure;
        hub.agentInput.mockImplementation(async () => {
            setTimeout(() => raiseFailure(model, { source: "offline", failure: network, at: 1 }), 100);
            throw new Error("no controller for block 1f0c");
        });
        await send(model);
        expect(shown()).toBe(network);
        expect(refusedSendOf(BLOCK_ID)?.text).toBe("see this");
    });

    /** `second` goes right after "see this" is refused, before the wait for srv's own row is over. */
    async function sendAtOnce(second: string): Promise<void> {
        hub.agentInput.mockRejectedValueOnce(new Error("no controller for block 1f0c")).mockResolvedValue(undefined);
        await withCommands(pane(), async (commands) => {
            await commands.sendWithState("see this", [], false, false);
            await commands.sendWithState(second, [], false, false);
            await vi.advanceTimersByTimeAsync(2_000);
        });
    }

    it("raises no row for a message that got through when sent again at once", async () => {
        await sendAtOnce("see this");
        expect(shown()).toBeUndefined();
        expect(getComposerDraft(BLOCK_ID) ?? "").toBe("");
    });

    it("still says the first was not sent when a different message gets through at once", async () => {
        await sendAtOnce("and this");
        expect(shown()?.title).toBe("Not sent. The agent isn't running in this pane. Restart the agent, then send again.");
        expect(getComposerDraft(BLOCK_ID)).toBe("see this");
    });

    // The second send's `TurnStart` finds no row: the first's cleared it, and its refusal has not been said yet.
    it("brings the earlier row back when the same message is refused twice at once", async () => {
        const model = pane();
        raiseFailure(model, { source: "live", failure: LIMIT, at: Date.now() });
        await vi.advanceTimersByTimeAsync(5_000);
        hub.agentInput.mockRejectedValue(new Error("The agent couldn't open a session (see the error above). Fix that, then restart the agent."));
        await withCommands(model, async (commands) => {
            await commands.sendWithState("see this", [], false, false);
            await commands.sendWithState("see this", [], false, false);
            await vi.advanceTimersByTimeAsync(2_000);
        });
        expect(shown()).toBe(LIMIT);
    });

    // With the failed turn's Retry waiting behind the first refusal's row, the second send takes that row down, and the
    // pane is idle again before the second refusal is said: the old turn's row must not slip in and stand for it.
    /** A failed turn whose Retry is on its way, behind the real refusal rows; `reject` answers it. */
    function retryOnItsWay() {
        const model = pane();
        let answer!: (outcome: "rejected") => void;
        const { recovery, dispose } = createRoot((dispose) => {
            const [mark, saveMark] = createSignal<RetryMark | null>(null);
            const recovery = createFailedTurnRecovery({
                failure: () => model.state.failure,
                started: () => null,
                tracked: () => true,
                api: () => "offline",
                retrying: () => false,
                ready: () => true,
                working: () => workingFromPhase(model.state.turnPhase),
                refusalUnsaid: () => refusalUnsaid(BLOCK_ID),
                accepted: () => lastAccepted(BLOCK_ID),
                held: () => 0,
                document: () => [{ type: "user_message", id: "u", message: "build it" } as DocumentNode],
                ownSend: () => ({ rowId: "u", text: "build it" }),
                autoRetryOn: () => true,
                deliver: () => {
                    model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
                    model.dispatchPane({ type: "TurnStartFailed" }, "system");
                    return new Promise((resolve) => (answer = resolve));
                },
                restoreFailure: (f) => raiseFailure(model, { source: "offline", failure: f.data, at: f.at, system: true }),
                clearFailure: () => {},
                storage: { mark, saveMark },
                lock: keyedLock(new Map(), BLOCK_ID),
                now: () => Date.now(),
            });
            return { recovery, dispose };
        });
        const network = { code: "network", title: "Can't reach the API", detail: "", retryable: true } as AgentFailure;
        raiseFailure(model, { source: "live", failure: network, at: Date.now() });
        expect(recovery.retry()).toBe(true);
        return { model, recovery, dispose, reject: () => answer("rejected") };
    }

    it("says a second message was not sent while a failed turn's Retry waits to come back", async () => {
        const { model, dispose, reject } = retryOnItsWay();
        hub.agentInput.mockRejectedValue(new Error("no controller for block 1f0c"));
        await send(model, { text: "first" });
        reject();
        await vi.advanceTimersByTimeAsync(0);
        setComposerDraft(BLOCK_ID, "");
        await send(model, { text: "second" });
        expect(shown()?.title).toContain("Not sent.");
        expect(getComposerDraft(BLOCK_ID)).toBe("second");
        dispose();
    });

    // Stopped, the second message's turn never completes, and the older Retry must not come back after it.
    it("drops the waiting Retry once a later message is taken", async () => {
        const { model, recovery, dispose, reject } = retryOnItsWay();
        hub.agentInput.mockRejectedValueOnce(new Error("no controller for block 1f0c")).mockResolvedValue(undefined);
        await send(model, { text: "first" });
        reject();
        await vi.advanceTimersByTimeAsync(0);
        setComposerDraft(BLOCK_ID, "");
        await send(model, { text: "second" });
        // The turn ends without completing.
        model.dispatchPane({ type: "TurnStartFailed" }, "system");
        await vi.advanceTimersByTimeAsync(0);
        expect(shown()).toBeUndefined();
        expect(recovery.retry()).toBe(false);
        dispose();
    });

    it("holds no row back for a refused Retry: its turn's row returns at once", async () => {
        hub.agentInput.mockRejectedValue(new Error("no controller for block 1f0c"));
        await withCommands(pane(), async (commands) => {
            await commands.sendWithState("see this", [], false, true);
            expect(refusalUnsaid(BLOCK_ID)).toBe(false);
            await commands.sendWithState("and this", [], false, false);
            expect(refusalUnsaid(BLOCK_ID)).toBe(true);
            await vi.advanceTimersByTimeAsync(2_000);
            expect(refusalUnsaid(BLOCK_ID)).toBe(false);
        });
    });

    it("puts nothing back when the second of two identical held messages gets through", async () => {
        const model = pane();
        model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
        hub.agentInput.mockRejectedValueOnce(new Error("no controller for block 1f0c")).mockResolvedValue(undefined);
        await withCommands(model, async (commands) => {
            await commands.sendWithState("see this", [], false, false);
            await commands.sendWithState("see this", [], false, false);
            await commands.flushHeldMessages();
            await vi.advanceTimersByTimeAsync(2_000);
        });
        expect(hub.agentInput).toHaveBeenCalledTimes(2);
        expect(getComposerDraft(BLOCK_ID) ?? "").toBe("");
        expect(refusedSendOf(BLOCK_ID)).toBeUndefined();
        expect(shown()).toBeUndefined();
    });

    // A held message goes out with no `TurnStart`, so nothing else would take an older not-sent row down.
    it("loses the row when a held message gets through", async () => {
        const model = pane();
        model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
        hub.agentInput.mockRejectedValueOnce(new Error("no controller for block 1f0c")).mockResolvedValue(undefined);
        await send(model, { busy: true });
        expect(shown()).toBeDefined();
        await send(model, { busy: true });
        expect(shown()).toBeUndefined();
    });

    it("keeps the row when AgentMux's own message gets through: the person's words have still not gone", async () => {
        const model = pane();
        model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
        hub.agentInput.mockRejectedValueOnce(new Error("no controller for block 1f0c")).mockResolvedValue(undefined);
        await send(model, { busy: true });
        await send(model, { busy: true, text: STARTUP, system: true });
        expect(sent().at(-1)).toEqual([STARTUP, true]);
        expect(shown()?.title).toContain("Not sent.");
    });

    it("says the newer reason when a held message is refused too", async () => {
        const model = pane();
        model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
        hub.agentInput.mockRejectedValueOnce(new Error("no controller for block 1f0c")).mockRejectedValue(new Error("a turn is running"));
        await send(model, { busy: true });
        await send(model, { busy: true });
        expect(shown()?.title).toBe("Not sent. The agent is busy with a turn. Send again when it ends.");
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
