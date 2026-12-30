// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An answer goes out as a follow-up when the question itself can no longer be answered, and srv refuses it: the question
 * comes back with the answer still filled in. With the real send, the real document and the real panel.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ agentInput: vi.fn(), agentAnswer: vi.fn(), agentCancel: vi.fn() }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentAnswerCommand: (...args: unknown[]) => hub.agentAnswer(...args),
        AgentCancelCommand: (...args: unknown[]) => hub.agentCancel(...args),
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        SetMetaCommand: async () => {},
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";
import { resetQuestionTimersForTests } from "@/app/store/question-timer";
import type { AgentFailure } from "@/types/rpc/AgentFailure";
import type { ToolNode } from "../../../agent-model/types";
import { AgentQuestionPanel } from "../components/AgentQuestionPanel";
import { raiseFailure } from "../failure/failure-writer";
import { resetRefusedAnswersForTests } from "../failure/refused-answer";
import { forgetRefusedSend, refusedSendOf, sendRefused } from "../failure/refused-send";
import { restoreRefusedSend } from "../failure/refused-send-restore";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { useAgentCommands } from "./useAgentCommands";
import { resetAskedQuestionsForTests, useAgentQuestions } from "./useAgentQuestions";

const BLOCK_ID = "block-answer-refused";
const LIMIT = { code: "usage_limit", title: "Usage limit reached", detail: "", retryable: false } as AgentFailure;
const NOT_HELD = "no pending AskUserQuestion for tool_use_id q1";

const question = (): ToolNode => ({
    type: "tool",
    id: "q1",
    tool: "Other",
    toolName: "AskUserQuestion",
    params: {},
    status: "awaiting_answer",
    collapsed: false,
    summary: "❓ Waiting for your answer",
    question: {
        type: "ask_user_question",
        tool_use_id: "q1",
        questions: [
            { question: "Which plan?", header: "Plan", multiSelect: false, options: [{ label: "Keep" }, { label: "Move" }] },
            { question: "Which parts?", header: "Parts", multiSelect: true, options: [{ label: "Schema" }, { label: "Data" }] },
        ],
        live: true,
    },
});

type Hooks = { commands: ReturnType<typeof useAgentCommands>; questions: ReturnType<typeof useAgentQuestions> };

/** The pane with the question open, its hooks and its panel; `mount` again is a tab switch back. */
function mount(model: AgentPaneModel): Hooks & { unmount: () => void } {
    let hooks!: Hooks;
    const { unmount } = render(() => {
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
        const questions = useAgentQuestions({
            blockId: BLOCK_ID,
            getDocument: () => model.document(),
            sendNote: (note, answerFor) => commands.sendWithState(note, [], true, false, answerFor),
            turnLive: () => true,
            turnStopped: () => false,
            log: () => {},
        });
        hooks = { commands, questions };
        return (
            <AgentQuestionPanel
                blockId={BLOCK_ID}
                pending={questions.pendingQuestions}
                mayAutoAnswer={questions.mayAutoAnswer}
                onAnswer={questions.handleAnswer}
                onCancel={questions.handleCancel}
            />
        );
    });
    return { ...hooks, unmount };
}

let model: AgentPaneModel;

function openPane(): Hooks & { unmount: () => void } {
    model = registerPane(BLOCK_ID, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    model.dispatchDoc({ type: "HistoryRestored", fromSnapshot: true, nodes: [question()] });
    return mount(model);
}

const settle = () => vi.advanceTimersByTimeAsync(2_000);
const node = () => model.document()[0] as ToolNode;
const box = (name: RegExp) => screen.getByRole(/Keep|Move/.test(name.source) ? "radio" : "checkbox", { name }) as HTMLInputElement;
const other = (i: number) => screen.getAllByPlaceholderText(/Type a custom answer/)[i] as HTMLInputElement;
const submit = () => fireEvent.click(screen.getByRole("button", { name: /Submit answer/ }));
const sent = () => hub.agentInput.mock.calls.map((c) => (c[1] as { message: string }).message);

const NOTE = "[AgentMux] The person answered your question: Plan: Keep; Parts: Schema, Data, Other: and the index";

/** Keep, Schema and Data, and a typed addition; then Submit. */
async function answer(): Promise<void> {
    fireEvent.click(box(/Keep/));
    fireEvent.click(box(/Schema/));
    fireEvent.click(box(/Data/));
    fireEvent.input(other(1), { target: { value: "and the index" } });
    submit();
    await settle();
}

function expectFilledIn(): void {
    expect(node().status).toBe("awaiting_answer");
    expect(box(/Keep/).checked).toBe(true);
    expect(box(/Move/).checked).toBe(false);
    expect(box(/Schema/).checked).toBe(true);
    expect(box(/Data/).checked).toBe(true);
    expect(other(1).value).toBe("and the index");
}

beforeEach(() => {
    vi.useFakeTimers();
    resetAskedQuestionsForTests();
    resetRefusedAnswersForTests();
    for (const f of [hub.agentInput, hub.agentAnswer, hub.agentCancel]) f.mockReset();
    hub.agentAnswer.mockRejectedValue(new Error(NOT_HELD));
    hub.agentCancel.mockResolvedValue(undefined);
    hub.agentInput.mockResolvedValue({});
});
afterEach(() => {
    cleanup();
    resetQuestionTimersForTests();
    vi.useRealTimers();
    forgetRefusedSend(BLOCK_ID);
    setComposerDraft(BLOCK_ID, "");
    unregisterPane(BLOCK_ID);
    resetDocSlots();
    resetPaneStateSlots();
});

describe("an answer whose follow-up srv refuses", () => {
    it("brings the question back with the ticks and the text still filled in", async () => {
        hub.agentInput.mockRejectedValueOnce(new Error("not signed in"));
        openPane();
        await answer();

        expect(sent()).toEqual([NOTE]);
        expectFilledIn();
        // It is the panel's to hold, not the composer's.
        expect(getComposerDraft(BLOCK_ID) ?? "").toBe("");
    });

    it("waits for the person: the timer does not send it by itself", async () => {
        hub.agentInput.mockRejectedValue(new Error("not signed in"));
        openPane();
        await answer();
        await vi.advanceTimersByTimeAsync(120_000);

        expect(sent()).toHaveLength(1);
        expectFilledIn();
    });

    it("is still filled in after a tab switch", async () => {
        hub.agentInput.mockRejectedValueOnce(new Error("not signed in"));
        const { unmount } = openPane();
        await answer();
        unmount();
        mount(model);

        expectFilledIn();
    });

    it("sends what was changed once it is submitted again, and nothing of the earlier answer", async () => {
        hub.agentInput.mockRejectedValueOnce(new Error("not signed in"));
        const { commands } = openPane();
        await answer();
        fireEvent.click(box(/Data/));
        submit();
        await settle();

        expect(node().status).toBe("success");
        expect(sent()[1]).toBe("[AgentMux] The person answered your question: Plan: Keep; Parts: Schema, Other: and the index");
        expect(refusedSendOf(BLOCK_ID)).toBeUndefined();
        expect(sendRefused(BLOCK_ID, commands.sendWithState)).toBeUndefined();
    });

    it("goes out with the row's Retry, and the question then reads as answered; refused again, it is back", async () => {
        // srv raises a row that can send along with its refusal, so the note stays kept for its Retry.
        const refuse = async () => {
            raiseFailure(model, { source: "live", failure: LIMIT, at: Date.now() });
            throw new Error("refused at the gate");
        };
        hub.agentInput.mockImplementationOnce(refuse).mockImplementationOnce(refuse);
        const { commands } = openPane();
        await answer();

        void sendRefused(BLOCK_ID, commands.sendWithState);
        expect(node().status).toBe("success");
        await settle();
        expectFilledIn();

        void sendRefused(BLOCK_ID, commands.sendWithState);
        await settle();
        expect(sent()).toEqual([NOTE, NOTE, NOTE]);
        expect(node()).toMatchObject({ status: "success", answerText: "Plan: Keep\nParts: Schema, Data, Other: and the index" });
        expect(refusedSendOf(BLOCK_ID)).toBeUndefined();
    });

    it("stays open once the failure row is dismissed or another message goes through", async () => {
        hub.agentInput.mockRejectedValueOnce(new Error("not signed in"));
        const { commands } = openPane();
        await answer();
        await restoreRefusedSend(BLOCK_ID);
        await commands.sendWithState("are you there?");
        await settle();

        expect(sent()).toEqual([NOTE, "are you there?"]);
        expectFilledIn();
    });

    it("is not sent by a later Retry once the person declines the question", async () => {
        hub.agentInput.mockRejectedValueOnce(new Error("not signed in"));
        const { commands } = openPane();
        await answer();
        fireEvent.click(screen.getByRole("button", { name: /^Cancel/ }));
        await settle();

        expect(node().status).toBe("denied");
        expect(sendRefused(BLOCK_ID, commands.sendWithState)).toBeUndefined();
    });

    it("comes back too when it was held behind a running turn and refused later", async () => {
        hub.agentInput.mockRejectedValueOnce(new Error("not signed in"));
        const { commands } = openPane();
        model.dispatchPane({ type: "TurnStart", at: Date.now(), content: "work" }, "user");
        await answer();
        expect(node().status).toBe("success");

        await commands.flushHeldMessages();
        await settle();
        expectFilledIn();
    });
});

describe("two questions queued, whose answers read the same", () => {
    const one = (id: string): ToolNode => ({
        ...question(),
        id,
        question: {
            type: "ask_user_question",
            tool_use_id: id,
            questions: [{ question: "Go on?", header: "Go", multiSelect: false, options: [{ label: "Keep" }, { label: "Move" }] }],
            live: true,
        },
    });
    const pick = async (label: RegExp) => {
        fireEvent.click(box(label));
        submit();
        await settle();
    };

    // Both are answered during a turn, so both notes are held until it is flushed.
    const answerBoth = async () => {
        model = registerPane(BLOCK_ID, { agentId: "agent-1" });
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        model.dispatchDoc({ type: "HistoryRestored", fromSnapshot: true, nodes: [one("q1"), one("q2")] });
        const hooks = mount(model);
        model.dispatchPane({ type: "TurnStart", at: Date.now(), content: "work" }, "user");
        await pick(/Keep/);
        await pick(/Keep/);
        await hooks.commands.flushHeldMessages();
        await settle();
        return hooks;
    };
    const statuses = () => model.document().map((n) => (n as ToolNode).status);
    const refuse = async () => {
        raiseFailure(model, { source: "live", failure: LIMIT, at: Date.now() });
        throw new Error("refused at the gate");
    };

    it("brings back the one whose note was refused, not the other", async () => {
        hub.agentInput.mockImplementationOnce(refuse);
        await answerBoth();

        expect(statuses()).toEqual(["awaiting_answer", "success"]);
    });

    it("keeps both when both are refused, and a Retry sends and settles both", async () => {
        hub.agentInput.mockImplementationOnce(refuse).mockImplementationOnce(refuse);
        const { commands } = await answerBoth();
        expect(statuses()).toEqual(["awaiting_answer", "awaiting_answer"]);

        void sendRefused(BLOCK_ID, commands.sendWithState);
        await settle();
        await commands.flushHeldMessages();
        await settle();

        expect(sent()).toHaveLength(4);
        expect(statuses()).toEqual(["success", "success"]);
    });
});

describe("a decline whose follow-up srv refuses", () => {
    const decline = async () => {
        fireEvent.click(screen.getByRole("button", { name: /^Cancel/ }));
        await settle();
    };
    beforeEach(() => {
        hub.agentCancel.mockRejectedValue(new Error(NOT_HELD));
    });

    it("brings the question back", async () => {
        hub.agentInput.mockRejectedValueOnce(new Error("not signed in"));
        openPane();
        await decline();

        expect(sent()).toEqual(["[AgentMux] The user declined to answer this question."]);
        expect(node().status).toBe("awaiting_answer");
        expect(getComposerDraft(BLOCK_ID) ?? "").toBe("");
    });

    it("reads as declined again once the row's Retry sends it", async () => {
        hub.agentInput.mockImplementationOnce(async () => {
            raiseFailure(model, { source: "live", failure: LIMIT, at: Date.now() });
            throw new Error("refused at the gate");
        });
        const { commands } = openPane();
        await decline();
        void sendRefused(BLOCK_ID, commands.sendWithState);
        await settle();

        expect(sent()).toHaveLength(2);
        expect(node().status).toBe("denied");
    });

    it("is not sent later once the person answers after all", async () => {
        hub.agentInput.mockRejectedValueOnce(new Error("not signed in"));
        const { commands } = openPane();
        await decline();
        await answer();

        expect(node().status).toBe("success");
        expect(sent()).toHaveLength(2);
        expect(sendRefused(BLOCK_ID, commands.sendWithState)).toBeUndefined();
    });
});

it("an answer refused outright, with no follow-up, is still filled in as well", async () => {
    hub.agentAnswer.mockRejectedValue(new Error("FORBIDDEN: only the person answers a question an agent asked"));
    openPane();
    await answer();

    expect(sent()).toEqual([]);
    expectFilledIn();
});

it("a decline that fails is open again, and the timer does not answer it", async () => {
    hub.agentCancel.mockRejectedValue(new Error("FORBIDDEN: only the person answers a question an agent asked"));
    openPane();
    fireEvent.click(screen.getByRole("button", { name: /^Cancel/ }));
    await settle();
    expect(node().status).toBe("awaiting_answer");

    await vi.advanceTimersByTimeAsync(120_000);
    expect(hub.agentAnswer).not.toHaveBeenCalled();
});
