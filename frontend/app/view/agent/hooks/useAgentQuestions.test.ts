// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pins the fallback-widening fix for the "flicker and revert" bug: a
 * PERSISTENT agent's `pending_questions` map is in-memory-only, scoped to
 * one controller instance — a fresh instance (pane reopen, or any process
 * respawn) starts empty even though the persisted transcript still shows
 * the question as the tail node. `AgentAnswerCommand` then fails with an
 * error that does NOT match the old, narrowly-gated `UNSUPPORTED_CONTROLLER`
 * check, so `handleAnswer` used to roll the optimistic "answered" state
 * straight back — the exact flicker a user reported live. Now falls back to
 * delivering the answer as a follow-up message for the `SAFE_TO_RETRY_VIA_FOLLOWUP`
 * allowlist of backend error shapes that structurally guarantee no send
 * happened — NOT for any failure (an RPC-engine-level timeout could mean the
 * control_response actually landed server-side, so that case still rolls
 * back rather than risking a duplicate delivery — reagent P2). See
 * docs/reports/REPORT_WORKING_STATE_REGRESSION_AND_STUCK_QUESTION_PANEL_2026_07_27.md §2.7/§2.8.
 *
 * Also covers `handleCancel` — the real protocol-level decline (Cancel
 * button / Escape) that replaced the old non-functional "Answer later"
 * minimize. Mirrors handleAnswer's fallback shape exactly: same
 * SAFE_TO_RETRY_VIA_FOLLOWUP allowlist, same "roll back on anything else"
 * reasoning, since `deny_question` shares the identical pending_questions
 * lookup as `answer_question` on the backend. See
 * docs/specs/SPEC_ASK_USER_QUESTION_ACCEPT_RECOMMENDED_BUTTON_2026_09_03.md,
 * docs/specs/SPEC_AGENT_CONTROL_PROTOCOL_2026_06_15.md.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ToolNode } from "../../../agent-model/types";

const hub = vi.hoisted(() => ({
    agentAnswer: vi.fn(),
    agentCancel: vi.fn(),
    dispatched: [] as unknown[],
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentAnswerCommand: (...args: unknown[]) => hub.agentAnswer(...args),
        AgentCancelCommand: (...args: unknown[]) => hub.agentCancel(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/agent-document-store", () => ({
    dispatch: (blockId: string, cmd: unknown) => hub.dispatched.push(cmd),
}));
vi.mock("@/app/store/agent-pane-state-store", () => ({
    fireEvent: vi.fn(),
}));

import { createSignal } from "solid-js";
import { formatDurationShort } from "@/util/format-time";
import { resetAskedQuestionsForTests, useAgentQuestions } from "./useAgentQuestions";

const BLOCK_ID = "b";
const TOOL_USE_ID = "tu-1";

/** `live`: the live stream parsed the question, so it was asked in this window's session and not read back from history. */
function pendingQuestionNode(live = false): ToolNode {
    return {
        type: "tool",
        id: "n1",
        name: "AskUserQuestion",
        status: "awaiting_answer",
        question: {
            tool_use_id: TOOL_USE_ID,
            questions: [{ question: "Pick one", options: ["a", "b"] }],
            ...(live ? { live: true } : {}),
        },
    } as unknown as ToolNode;
}

function updatedNodeFromDispatch(): ToolNode | undefined {
    const flush = hub.dispatched.find((c: any) => c.type === "StreamFlush") as any;
    return flush?.updatedNodes?.[0];
}

beforeEach(() => {
    resetAskedQuestionsForTests();
    hub.agentAnswer.mockReset();
    hub.agentCancel.mockReset();
    hub.dispatched.length = 0;
});
afterEach(() => {
    vi.clearAllMocks();
});

function setup(
    sendMessage: (m: string) => Promise<void>,
    log: (ch: string, msg: string) => void = () => {},
    turnLive: () => boolean = () => true,
    turn: { live?: boolean; stopped?: () => boolean } = {}
) {
    let handleAnswer!: ReturnType<typeof useAgentQuestions>["handleAnswer"];
    let handleCancel!: ReturnType<typeof useAgentQuestions>["handleCancel"];
    let mayAutoAnswer!: ReturnType<typeof useAgentQuestions>["mayAutoAnswer"];
    let dispose: () => void = () => {};
    createRoot((d) => {
        dispose = d;
        ({ handleAnswer, handleCancel, mayAutoAnswer } = useAgentQuestions({
            blockId: BLOCK_ID,
            getDocument: () => [pendingQuestionNode(turn.live)],
            sendNote: sendMessage,
            turnLive,
            turnStopped: turn.stopped ?? (() => false),
            log,
        }));
    });
    return { handleAnswer, handleCancel, mayAutoAnswer, dispose };
}

describe("useAgentQuestions — handleAnswer fallback", () => {
    it("keeps the optimistic 'answered' state and does not fall back when AgentAnswerCommand succeeds", async () => {
        hub.agentAnswer.mockResolvedValue(undefined);
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendMessage);

        handleAnswer({
            tool_use_id: TOOL_USE_ID,
            answers: [],
            answers_map: { "Pick one": "a" },
            answer_text: "Pick one: a",
            autoFilledCount: 0,
        });
        await Promise.resolve();
        await Promise.resolve();

        expect(sendMessage).not.toHaveBeenCalled();
        expect(updatedNodeFromDispatch()?.status).toBe("success");
        dispose();
    });

    // SPEC_ASK_USER_QUESTION_HISTORY_STYLING_2026_08_17.md: AnsweredQuestionMessage
    // renders `answerText` as message content, so it must carry the raw
    // answer with real newlines — NOT the `; `-flattened text baked into
    // `summary` for the one-line transcript log form.
    it("sets answerText to the raw, un-flattened answer text (real newlines, no icon prefix)", async () => {
        hub.agentAnswer.mockResolvedValue(undefined);
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendMessage);

        handleAnswer({
            tool_use_id: TOOL_USE_ID,
            answers: [],
            answers_map: { "Pick one": "a", "Pick two": "b" },
            answer_text: "Pick one: a\nPick two: b",
            autoFilledCount: 0,
        });
        await Promise.resolve();
        await Promise.resolve();

        const node = updatedNodeFromDispatch();
        expect(node?.answerText).toBe("Pick one: a\nPick two: b");
        expect(node?.summary).toBe("❓ Answered — Pick one: a; Pick two: b");
        expect(node?.timeoutNote).toBeUndefined();
        dispose();
    });

    // AnsweredQuestionMessage re-prints the original prompt as agent text
    // above the answer — flattened from `question.questions[].question`
    // BEFORE `question` itself is cleared on answer, since `question` is
    // what drives whether the panel still treats the node as pending.
    it("sets questionText from the original prompt(s), joined with a blank line for multiple questions", async () => {
        hub.agentAnswer.mockResolvedValue(undefined);
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendMessage);

        handleAnswer({
            tool_use_id: TOOL_USE_ID,
            answers: [],
            answers_map: { "Pick one": "a" },
            answer_text: "Pick one: a",
            autoFilledCount: 0,
        });
        await Promise.resolve();
        await Promise.resolve();

        const node = updatedNodeFromDispatch();
        expect(node?.questionText).toBe("Pick one");
        expect(node?.question).toBeUndefined();
        dispose();
    });

    // reagent P1 x2 on PR #2630: timeoutNote used to be parsed back out of
    // the decorated `summary` string at render time, which broke twice —
    // once because the "partly auto-answered" format embeds its own " — "
    // in the parenthetical, and again because the free-text ANSWER itself
    // can legally contain " — " too. Deriving it here, from the real
    // numeric counts, makes both bugs structurally impossible.
    it("sets timeoutNote from the real counts — unaffected by ' — ' inside the answer text", async () => {
        hub.agentAnswer.mockResolvedValue(undefined);
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendMessage);

        handleAnswer({
            tool_use_id: TOOL_USE_ID,
            answers: [
                { header: "Pick one", selected: [], other: "the answer — with its own em dash" },
                { header: "Pick two", selected: ["b"] },
                { header: "Pick three", selected: ["c"] },
            ],
            answers_map: { "Pick one": "the answer — with its own em dash", "Pick two": "b", "Pick three": "c" },
            answer_text: "the answer — with its own em dash\nb\nc",
            autoFilledCount: 2,
            autoTimeoutMs: 30_000,
        });
        await Promise.resolve();
        await Promise.resolve();

        const node = updatedNodeFromDispatch();
        expect(node?.timeoutNote).toBe("⏱️ Partly auto-answered (2/3 — no response in 30s)");
        expect(node?.answerText).toBe("the answer — with its own em dash\nb\nc");
        dispose();
    });

    it("sets timeoutNote for a fully auto-answered question", async () => {
        hub.agentAnswer.mockResolvedValue(undefined);
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendMessage);

        handleAnswer({
            tool_use_id: TOOL_USE_ID,
            answers: [{ header: "Pick one", selected: ["a"] }],
            answers_map: { "Pick one": "a" },
            answer_text: "a",
            autoFilledCount: 1,
            autoTimeoutMs: 120_000,
        });
        await Promise.resolve();
        await Promise.resolve();

        expect(updatedNodeFromDispatch()?.timeoutNote).toBe("⏱️ Auto-answered (no response in 2m)");
        dispose();
    });

    it("falls back to a follow-up message for a known-safe backend error — not just UNSUPPORTED_CONTROLLER", async () => {
        // The exact shape a fresh persistent controller instance returns
        // after a pane reopen — does NOT contain "UNSUPPORTED_CONTROLLER".
        hub.agentAnswer.mockRejectedValue(
            new Error(
                `no pending AskUserQuestion for tool_use_id ${TOOL_USE_ID} — this controller instance never recorded it`,
            ),
        );
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendMessage);

        handleAnswer({
            tool_use_id: TOOL_USE_ID,
            answers: [],
            answers_map: { "Pick one": "a" },
            answer_text: "Pick one: a",
            autoFilledCount: 0,
        });
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();

        expect(sendMessage).toHaveBeenCalledWith("[AgentMux] The person picked from the options you offered: Pick one: a");
        // Optimistic "answered" state is kept — the panel must not flicker
        // back to awaiting_answer just because the control-protocol path
        // failed; the follow-up message is the real delivery now.
        expect(updatedNodeFromDispatch()?.status).toBe("success");
        dispose();
    });

    // reagent P1: `opts.sendMessage` (handleSendMessage → useAgentCommands.ts's
    // deliverToBackend) swallows an AgentInputCommand RPC failure — its own
    // catch dispatches PendingMessageRejected/TurnStartFailed and returns
    // WITHOUT rethrowing, by design (most callers fire-and-forget it). A
    // `.catch()` on `sendMessage(...)` therefore never runs, even if the
    // mock here is a directly-rejecting function (which does NOT reflect the
    // real contract — the original version of this test made exactly that
    // mistake). Pin the honest behavior instead: once a known-safe error
    // triggers the fallback, the optimistic "success" state is kept
    // regardless of whether the follow-up delivery itself later fails —
    // there is no reliable signal to roll back on. Matches the pre-existing
    // Phase 2 (UNSUPPORTED_CONTROLLER) contract, which had this same
    // limitation before this PR touched anything.
    it("keeps the optimistic state even if the follow-up delivery itself fails — sendMessage never rejects in production", async () => {
        hub.agentAnswer.mockRejectedValue(new Error("no pending AskUserQuestion for tool_use_id tu-1"));
        // Mirrors the real contract: deliverToBackend's catch swallows the
        // RPC failure and resolves normally instead of rejecting.
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendMessage);

        handleAnswer({
            tool_use_id: TOOL_USE_ID,
            answers: [],
            answers_map: { "Pick one": "a" },
            answer_text: "Pick one: a",
            autoFilledCount: 0,
        });
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();

        expect(sendMessage).toHaveBeenCalledWith("[AgentMux] The person picked from the options you offered: Pick one: a");
        expect(updatedNodeFromDispatch()?.status).toBe("success");
        dispose();
    });

    // reagent P2: an RPC-engine-level timeout (EC-TIME) does NOT guarantee
    // the control_response was never sent — the handler could have
    // succeeded server-side even though the client sees a failure. Falling
    // back unconditionally would risk delivering the answer twice. Must
    // roll back instead of guessing, same as the pre-widening behavior.
    it("rolls back (does NOT fall back) on an unrecognized error like an RPC-engine timeout", async () => {
        hub.agentAnswer.mockRejectedValue(new Error("EC-TIME: timeout (5000ms)"));
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendMessage);

        handleAnswer({
            tool_use_id: TOOL_USE_ID,
            answers: [],
            answers_map: { "Pick one": "a" },
            answer_text: "Pick one: a",
            autoFilledCount: 0,
        });
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();

        expect(sendMessage).not.toHaveBeenCalled();
        const lastFlush = hub.dispatched[hub.dispatched.length - 1] as any;
        expect(lastFlush.updatedNodes[0].status).toBe("awaiting_answer");
        dispose();
    });
});

describe("useAgentQuestions — what goes to the agent when the question itself can't be answered", () => {
    const timedOut = {
        tool_use_id: TOOL_USE_ID,
        answers: [{ header: "Pick one", selected: ["a"] }],
        answers_map: { "Pick one": "a" },
        answer_text: "Pick one: a",
        autoFilledCount: 1,
        autoTimeoutMs: 30_000,
    };
    const settle = async () => {
        for (let i = 0; i < 4; i++) await Promise.resolve();
    };

    it.each([
        "no pending AskUserQuestion for tool_use_id tu-1",
        "persistent process not running",
        "no controller for block b",
        "UNSUPPORTED_CONTROLLER",
    ])("sends nothing for a default the timer filled in (%s): the question waits for the person", async (error) => {
        hub.agentAnswer.mockRejectedValue(new Error(error));
        const sendNote = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, mayAutoAnswer, dispose } = setup(sendNote);
        expect(mayAutoAnswer(TOOL_USE_ID)).toBe(true);

        handleAnswer(timedOut);
        await settle();

        expect(sendNote).not.toHaveBeenCalled();
        const lastFlush = hub.dispatched[hub.dispatched.length - 1] as any;
        expect(lastFlush.updatedNodes[0].status).toBe("awaiting_answer");
        expect(mayAutoAnswer(TOOL_USE_ID)).toBe(false);
        dispose();
    });

    it("says nobody answered when a default was held by srv and could not be handed on", async () => {
        hub.agentAnswer.mockRejectedValue(new Error("control_response send failed"));
        const sendNote = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendNote);

        handleAnswer(timedOut);
        await settle();

        expect(sendNote).toHaveBeenCalledWith(
            `[AgentMux] Nobody answered your question in ${formatDurationShort(30_000)}, so a default was used: Pick one: a`
        );
        dispose();
    });

    it("keeps the note on one line, whatever the labels hold", async () => {
        hub.agentAnswer.mockRejectedValue(new Error("persistent process not running"));
        const sendNote = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendNote);

        handleAnswer({ ...timedOut, answer_text: "Pick one: a\r\nPick two: b\u2028c", autoFilledCount: 0 });
        await settle();

        expect(sendNote).toHaveBeenCalledWith("[AgentMux] The person picked from the options you offered: Pick one: a; Pick two: b; c");
        dispose();
    });

    // A one-shot agent (a container agent) ends its turn with the question open: srv never holds it.
    const noHold = new Error("agent.answer: UNSUPPORTED_CONTROLLER");
    const ended = () => false;

    it("still sends a default, as a note, for a one-shot agent asked in this session", async () => {
        hub.agentAnswer.mockRejectedValue(noHold);
        const sendNote = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, mayAutoAnswer, dispose } = setup(sendNote, () => {}, ended, { live: true });
        expect(mayAutoAnswer(TOOL_USE_ID)).toBe(true);

        handleAnswer(timedOut);
        await settle();

        expect(sendNote).toHaveBeenCalledWith(
            `[AgentMux] Nobody answered your question in ${formatDurationShort(30_000)}, so a default was used: Pick one: a`
        );
        dispose();
    });

    it("sends a one-shot agent nothing for a question read back after a relaunch", async () => {
        hub.agentAnswer.mockRejectedValue(noHold);
        const sendNote = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, mayAutoAnswer, dispose } = setup(sendNote, () => {}, ended);
        expect(mayAutoAnswer(TOOL_USE_ID)).toBe(false);

        handleAnswer(timedOut);
        await settle();

        expect(sendNote).not.toHaveBeenCalled();
        dispose();
    });

    const stoppedSince = new Error("agent.answer: UNSUPPORTED_CONTROLLER: answering AskUserQuestion STOPPED_SINCE_ITS_LAST_TURN");

    it("sends a one-shot agent no default once it was stopped while the pane was away: the question waits", async () => {
        hub.agentAnswer.mockRejectedValue(stoppedSince);
        setup(vi.fn(), () => {}, ended, { live: true }).dispose();
        const sendNote = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, mayAutoAnswer, dispose } = setup(sendNote, () => {}, ended);

        handleAnswer(timedOut);
        await settle();

        expect(sendNote).not.toHaveBeenCalled();
        expect(mayAutoAnswer(TOOL_USE_ID)).toBe(false);
        dispose();
    });

    it("still sends a stopped one-shot agent what the person picked by hand", async () => {
        hub.agentAnswer.mockRejectedValue(stoppedSince);
        const sendNote = vi.fn().mockResolvedValue(undefined);
        const { handleAnswer, dispose } = setup(sendNote, () => {}, ended, { live: true });

        handleAnswer({ ...timedOut, autoFilledCount: 0 });
        await settle();

        expect(sendNote).toHaveBeenCalledWith("[AgentMux] The person picked from the options you offered: Pick one: a");
        dispose();
    });

    it("keeps timing a question it saw asked, after the pane mounts again and reads it from history", () => {
        setup(vi.fn(), () => {}, ended, { live: true }).dispose();
        const again = setup(vi.fn(), () => {}, ended);
        expect(again.mayAutoAnswer(TOOL_USE_ID)).toBe(true);
        again.dispose();
    });

    it("neither times nor answers a question by default once the person stopped the agent", async () => {
        hub.agentAnswer.mockRejectedValue(noHold);
        const sendNote = vi.fn().mockResolvedValue(undefined);
        const [stopped, setStopped] = createSignal(false);
        const [live, setLive] = createSignal(true);
        const { handleAnswer, mayAutoAnswer, dispose } = setup(sendNote, () => {}, live, { live: true, stopped });
        expect(mayAutoAnswer(TOOL_USE_ID)).toBe(true);

        setStopped(true);
        setLive(false);
        expect(mayAutoAnswer(TOOL_USE_ID)).toBe(false);
        setStopped(false); // a later turn
        setLive(true);
        expect(mayAutoAnswer(TOOL_USE_ID)).toBe(false);

        handleAnswer(timedOut);
        await settle();

        expect(sendNote).not.toHaveBeenCalled();
        dispose();
    });

    it("does not time a question while the turn is not live", () => {
        const { mayAutoAnswer, dispose } = setup(vi.fn(), () => {}, () => false);
        expect(mayAutoAnswer(TOOL_USE_ID)).toBe(false);
        dispose();
    });
});

describe("useAgentQuestions — handleCancel fallback", () => {
    it("transitions to status 'denied' and does not fall back when AgentCancelCommand succeeds", async () => {
        hub.agentCancel.mockResolvedValue(undefined);
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleCancel, dispose } = setup(sendMessage);

        handleCancel(TOOL_USE_ID);
        await Promise.resolve();
        await Promise.resolve();

        expect(hub.agentCancel).toHaveBeenCalledTimes(1);
        const [, cancelData] = hub.agentCancel.mock.calls[0];
        expect(cancelData).toEqual({ blockid: BLOCK_ID, tool_use_id: TOOL_USE_ID });
        expect(sendMessage).not.toHaveBeenCalled();
        const node = updatedNodeFromDispatch();
        // "denied", not "success" — this is a decline, not an answer. Reuses
        // the existing first-class ToolNode status rather than a new one.
        expect(node?.status).toBe("denied");
        expect(node?.question).toBeUndefined();
        // No fake answer — answerText intentionally stays unset so ToolBlock's
        // isAnsweredQuestion() gate (answerText != null) can't mistake this
        // for a real answer.
        expect(node?.answerText).toBeUndefined();
        dispose();
    });

    it("sets questionText from the original prompt(s), same extraction as handleAnswer", async () => {
        hub.agentCancel.mockResolvedValue(undefined);
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleCancel, dispose } = setup(sendMessage);

        handleCancel(TOOL_USE_ID);
        await Promise.resolve();
        await Promise.resolve();

        expect(updatedNodeFromDispatch()?.questionText).toBe("Pick one");
        dispose();
    });

    it("falls back to a follow-up message for a known-safe backend error — the same SAFE_TO_RETRY_VIA_FOLLOWUP allowlist handleAnswer uses", async () => {
        // deny_question shares the identical pending_questions lookup as
        // answer_question, so it produces the identical error shape after a
        // pane reopen / process respawn.
        hub.agentCancel.mockRejectedValue(
            new Error(
                `no pending AskUserQuestion for tool_use_id ${TOOL_USE_ID} — this controller instance never recorded it`,
            ),
        );
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleCancel, dispose } = setup(sendMessage);

        handleCancel(TOOL_USE_ID);
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();

        // Exact literal, not a substring match — this is the frontend half of
        // the cross-file sync pinned by persistent/tests/send_input.rs's
        // ask_user_question_deny_message_matches_frontend_cancel_fallback_text.
        // See CANCEL_FALLBACK_MESSAGE's own comment: no shared constant
        // crosses the Rust/TypeScript boundary, so both literals are
        // hand-copied and must be updated together.
        expect(sendMessage).toHaveBeenCalledWith("[AgentMux] The user declined to answer this question.");
        // Optimistic "denied" state is kept, same reasoning as handleAnswer's
        // equivalent case: the panel must not flicker back to
        // awaiting_answer just because the control-protocol path failed.
        expect(updatedNodeFromDispatch()?.status).toBe("denied");
        dispose();
    });

    // reagent P2's reasoning (see the handleAnswer test above) applies
    // identically here: an RPC-engine-level timeout does not prove the deny
    // was never delivered, so it must roll back rather than guess.
    it("rolls back (does NOT fall back) on an unrecognized error like an RPC-engine timeout", async () => {
        hub.agentCancel.mockRejectedValue(new Error("EC-TIME: timeout (5000ms)"));
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const { handleCancel, dispose } = setup(sendMessage);

        handleCancel(TOOL_USE_ID);
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();

        expect(sendMessage).not.toHaveBeenCalled();
        const lastFlush = hub.dispatched[hub.dispatched.length - 1] as any;
        expect(lastFlush.updatedNodes[0].status).toBe("awaiting_answer");
        dispose();
    });
});

// A refusal from srv ("FORBIDDEN: only the person answers ...") is none of the SAFE_TO_RETRY_VIA_FOLLOWUP shapes: the
// answer must not be re-sent as a follow-up turn (that would put the words in the agent's conversation by another
// route), the panel comes back, and the reason is logged.
describe("useAgentQuestions — a refused answer or cancel", () => {
    const FORBIDDEN = "FORBIDDEN: only the person answers a question an agent asked (this connection isn't the AgentMux window)";

    it.each(["answer", "cancel"] as const)("rolls back and logs the reason for a refused %s, with no follow-up", async (which) => {
        hub.agentAnswer.mockRejectedValue(new Error(FORBIDDEN));
        hub.agentCancel.mockRejectedValue(new Error(FORBIDDEN));
        const sendMessage = vi.fn().mockResolvedValue(undefined);
        const log = vi.fn();
        const { handleAnswer, handleCancel, dispose } = setup(sendMessage, log);

        if (which === "answer") {
            handleAnswer({
                tool_use_id: TOOL_USE_ID,
                answers: [],
                answers_map: { "Pick one": "a" },
                answer_text: "Pick one: a",
                autoFilledCount: 0,
            });
        } else {
            handleCancel(TOOL_USE_ID);
        }
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();

        expect(sendMessage).not.toHaveBeenCalled();
        const lastFlush = hub.dispatched[hub.dispatched.length - 1] as any;
        expect(lastFlush.updatedNodes[0].status).toBe("awaiting_answer");
        expect(log).toHaveBeenCalledWith("error", expect.stringContaining("only the person answers a question"));
        dispose();
    });
});
