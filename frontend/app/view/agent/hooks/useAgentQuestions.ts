// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * useAgentQuestions — AskUserQuestion queue, waiting-ambient tone effect,
 * and the answer-delivery handler.
 *
 * Extracted verbatim from agent-view.tsx. `pendingQuestions()` returns
 * every ToolNode in `awaiting_answer` with a `question` (oldest first).
 * The waiting tone fires `waiting-for-input` / `waiting-ended` pane events
 * as the queue transitions empty↔non-empty. `handleAnswer` optimistically
 * transitions the node and delivers the answer over the persistent
 * controller. Where the question itself can no longer be answered, what the
 * person chose goes as a follow-up turn in AgentMux's own note, never as
 * words the person typed. A default the timer filled in goes that way only to a
 * one-shot agent, whose turn ends with the question open, for a question asked
 * in this window's session by an agent nobody stopped, here or from elsewhere;
 * otherwise it is not sent, and the question waits for the person
 * (`mayAutoAnswer`). A follow-up that srv refuses brings the question back with
 * the answer still filled in, untimed (failure/refused-answer.ts).
 * `handleCancel` is the same shape for a REAL protocol-level decline (Cancel
 * button / Escape) — see docs/specs/SPEC_AGENT_CONTROL_PROTOCOL_2026_06_15.md.
 *
 * Spec: docs/specs/SPEC_ASK_USER_QUESTION_2026_06_15.md.
 *
 * NOTE ON ORDERING: the caller invokes this hook at the SAME point the
 * inline logic used to live (queue + waiting-tone effect were created
 * before handleSendMessage; handleAnswer was defined after). Because
 * `sendNote` is only *called* from within handleAnswer's async
 * catch — never during hook setup — passing it as a thunk preserves the
 * original reactive semantics. The createEffect on pendingQuestions is
 * created in the same relative order as before.
 */

import { createEffect, createSignal, on, onCleanup, untrack } from "solid-js";
import { dispatch as dispatchDoc, dispatchIfRegistered } from "@/app/store/agent-document-store";
import { ANSWER_NOTE_STARTS, DECLINE_NOTE } from "@/app/store/agent-document/answer-note";
import { endWaitingForYou, isAgentWaitingForYou, startWaitingForYou } from "@/app/notification/waiting-for-you";
import { reconcileWhenHistoryLoads, syncAwaitingUser } from "./awaiting-user";
import { getPaneModel } from "@/app/store/agent-pane-registration";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { MOS } from "@/app/store/global";
import { META_AWAITING_USER } from "@/app/store/swarm-line";
import type { AskUserQuestionAnswer, DocumentNode, ToolNode } from "../../../agent-model/types";
import type { AnswerOutcome } from "../components/AgentQuestionPanel";
import { dropEarlierAnswer, fillInAgain, rememberAnswerNote } from "../failure/refused-answer";
import { forgetRefusedAnswer } from "../failure/refused-send";
import type { LogFn } from "./useAgentControllerStatus";
import { formatDurationShort } from "@/util/format-time";

interface UseAgentQuestionsOptions {
    blockId: string;
    getDocument: () => DocumentNode[];
    /** The follow-up fallback: sends text of AgentMux's own to the agent, never as the person's typed words. */
    /** `answerFor`: the tool use id of the question the note answers or declines. */
    sendNote: (note: string, answerFor: string) => Promise<void>;
    /** Whether the agent's turn is running and not stopping. */
    turnLive: () => boolean;
    /** Whether the person's stop is in flight, or ended the last turn. */
    turnStopped: () => boolean;
    log: LogFn;
}

// Error shapes where the backend GUARANTEES the control_response was never
// sent — every one of these is returned by `agent.answer`/`agent.cancel`'s
// handlers or `PersistentSubprocessController::answer_question`/
// `deny_question` (agentmux-srv's websocket.rs / blockcontroller/persistent/input.rs)
// strictly BEFORE (or instead of) the `tx.try_send(control_response...)` call,
// so falling back to the follow-up-message path can never duplicate-deliver
// for either command — both share the identical pending_questions lookup and
// error wording, verified against the current source, not assumed.
// Deliberately an allowlist, not a blocklist: an RPC-engine-level failure
// (e.g. the "EC-TIME: timeout" the engine's own `tokio::time::timeout` wrapper can
// emit under executor saturation — crates/srv-core/src/backend/rpc/engine.rs)
// does NOT carry the same guarantee: the handler could have completed
// tx.try_send successfully server-side even though the client sees an
// error. Falling back unconditionally for THAT case would risk delivering
// the answer twice (once via control protocol, once via follow-up
// message). Anything not matching this allowlist — including EC-TIME and
// any other unrecognized error — falls through to the original,
// conservative rollback instead of guessing.
const SAFE_TO_RETRY_VIA_FOLLOWUP = [
    "no pending AskUserQuestion",
    "UNSUPPORTED_CONTROLLER",
    "no controller for block",
    "persistent process not running",
    "control_response send failed",
] as const;

interface UseAgentQuestionsResult {
    pendingQuestions: () => ToolNode[];
    handleAnswer: (outcome: AnswerOutcome) => void;
    handleCancel: (toolUseId: string) => void;
    /** Whether the timer may answer this question for the person. */
    mayAutoAnswer: (toolUseId: string) => boolean;
}

/** The delivery error of a one-shot agent: its turn has ended, so srv never holds its question. */
const ONE_SHOT = "UNSUPPORTED_CONTROLLER";

/** What srv adds to that error when the agent was stopped after its last turn began, from here or from elsewhere: a
 *  pane that was not mounted then has no other way to know. */
const STOPPED_SINCE = "STOPPED_SINCE_ITS_LAST_TURN";

/** The questions this window saw asked (`true`), or saw the person stop the agent on or an answer to fail (`false`), by
 *  block and tool use id. It outlives a pane's unmount (a tab switch), not a reload or a relaunch. */
const [asked, setAsked] = createSignal<ReadonlyMap<string, boolean>>(new Map<string, boolean>());

export function resetAskedQuestionsForTests(): void {
    setAsked(new Map<string, boolean>());
}

/** The one delivery error after which srv did hold the question when it was answered. */
const HELD_BUT_NOT_SENT = "control_response send failed";

/** AgentMux's note for an answer the question itself could not be given. One line: the labels in it are the agent's own words,
 *  and none of them may start a line. */
function answerNote(outcome: AnswerOutcome): string {
    const answers = outcome.answer_text.replace(/[\r\n\u2028\u2029]+/g, "; ");
    const waited = outcome.autoTimeoutMs != null ? `in ${formatDurationShort(outcome.autoTimeoutMs)}` : "in time";
    const how =
        outcome.autoFilledCount === 0
            ? outcome.answers.some((a) => a.other)
                ? ANSWER_NOTE_STARTS.typed
                : ANSWER_NOTE_STARTS.picked
            : outcome.autoFilledCount === outcome.answers.length
              ? `${ANSWER_NOTE_STARTS.timedOut} ${waited}, so a default was used`
              : ANSWER_NOTE_STARTS.partly;
    return `[AgentMux] ${how}: ${answers}`;
}

/** Fixed, client-side mirror of the server's decline message — used only for
 *  the SAFE_TO_RETRY_VIA_FOLLOWUP fallback text (a plain follow-up turn when
 *  the control protocol itself is unavailable). The actual protocol-level
 *  decline text is server-owned (ASK_USER_QUESTION_DENY_MESSAGE in
 *  crates/srv-core/src/backend/blockcontroller/persistent/mod.rs) — this is not read
 *  from there, just worded identically so the model sees the same
 *  explanation either way.
 *
 *  KEEP IN SYNC: no shared constant crosses the Rust/TypeScript boundary for
 *  a plain string literal, so this has to be hand-copied. If you change this
 *  string, update ASK_USER_QUESTION_DENY_MESSAGE too — persistent/tests/send_input.rs's
 *  `ask_user_question_deny_message_matches_frontend_cancel_fallback_text`
 *  pins the literal on that side; the "handleCancel fallback" describe block
 *  in useAgentQuestions.test.ts (asserting `sendMessage` was called with this
 *  exact text) pins it here. Neither test can see the other language's constant. */
const CANCEL_FALLBACK_MESSAGE = DECLINE_NOTE;

/** The question's node once `outcome` is its answer. */
function answeredNode(n: ToolNode, outcome: AnswerOutcome): ToolNode {
    // The transcript summary prefix distinguishes three bands by how
    // much of this outcome came from the 30s auto-timeout rather than
    // the user (SPEC_ASK_USER_QUESTION_AUTO_TIMEOUT_2026_08_06.md §2.5):
    // a plain boolean would have conflated "user answered some
    // questions, the timeout filled the rest" with "user never touched
    // anything," which matters for anyone auditing the transcript later.
    const flatText = outcome.answer_text.replace(/\n/g, "; ");
    // Computed from the real counts, not parsed back out of a decorated
    // string later — reagent P1 x2 on PR #2630: both `indexOf` and
    // `lastIndexOf` on `summary`'s " — " separator broke the moment the
    // free-text answer itself could contain " — " (unconstrained user/
    // agent-authored content per AskUserQuestionAnswer.other /
    // AskUserQuestionOption.label). Deriving it here, from
    // `outcome.autoFilledCount`/`outcome.answers.length` directly,
    // makes that whole class of bug impossible — there's no string to
    // misparse.
    // The timeout the panel actually ran with (`agent:askquestiontimeoutms`).
    const noResponse =
        outcome.autoTimeoutMs != null ? `no response in ${formatDurationShort(outcome.autoTimeoutMs)}` : "no response";
    const timeoutNote =
        outcome.autoFilledCount === 0
            ? undefined
            : outcome.autoFilledCount === outcome.answers.length
              ? `⏱️ Auto-answered (${noResponse})`
              : `⏱️ Partly auto-answered (${outcome.autoFilledCount}/${outcome.answers.length} — ${noResponse})`;
    const summary =
        outcome.autoFilledCount === 0 ? `❓ Answered — ${flatText}` : `${timeoutNote} — ${flatText}`;
    // Flatten the original prompt(s) to plain text BEFORE `question`
    // is cleared below — AnsweredQuestionMessage re-prints this as
    // ordinary agent text so the resolved node reads as a real
    // question-then-answer exchange, not just the answer half.
    // Header/options are the interactive panel's own affordance and
    // don't belong in a read-back of "what the agent said."
    const questionText = n.question?.questions.map((q) => q.question).join("\n\n");
    return {
        ...n,
        status: "success",
        question: undefined,
        summary,
        // Raw text (real newlines), not the flattened `flatText`
        // above — this drives AnsweredQuestionMessage's display,
        // which should read like a real typed message, not a log
        // line. See SPEC_ASK_USER_QUESTION_HISTORY_STYLING_2026_08_17.md.
        answerText: outcome.answer_text,
        timeoutNote,
        questionText,
    };
}

/** The question is answered or declined anew: a refused answer to it is no longer filled in, nor sent by a Retry. */
function forgetEarlierAnswer(blockId: string, toolUseId: string): void {
    dropEarlierAnswer(blockId, toolUseId);
    forgetRefusedAnswer(blockId, toolUseId);
}

/** Which questions the timer may answer, and whether a default it filled in may still go out as a follow-up turn. */
function useAskedQuestions(opts: UseAgentQuestionsOptions, pendingQuestions: () => ToolNode[]) {
    // Questions srv said it does not hold (a stop, a restart, a new process): they are no longer timed.
    const [unheld, setUnheld] = createSignal<ReadonlySet<string>>(new Set<string>());
    const askedKey = (toolUseId: string) => `${opts.blockId}:${toolUseId}`;
    createEffect(() => {
        const stopped = opts.turnStopped();
        for (const n of pendingQuestions()) {
            const key = askedKey(n.question!.tool_use_id);
            const seen = untrack(asked).get(key);
            if (stopped ? seen !== false : n.question!.live && seen === undefined) {
                setAsked(new Map(untrack(asked)).set(key, !stopped));
            }
        }
    });
    // Timed while the turn that asked is live, and after it for a question asked in this session (a one-shot agent's turn
    // ends with its question open); never once the person stopped the agent, or srv said it does not hold the question.
    const mayAutoAnswer = (toolUseId: string) => {
        const seen = asked().get(askedKey(toolUseId));
        return !unheld().has(toolUseId) && seen !== false && (opts.turnLive() || seen === true);
    };
    // A default the timer filled in follows up only where srv held the question, or for a one-shot agent asked
    // in this session and not stopped. One left from before a stop or a restart waits for the person.
    const holdBackDefault = (outcome: AnswerOutcome, msg: string): boolean => {
        const oneShotHere = msg.includes(ONE_SHOT) && !msg.includes(STOPPED_SINCE) && asked().get(askedKey(outcome.tool_use_id)) === true;
        if (outcome.autoFilledCount === 0 || msg.includes(HELD_BUT_NOT_SENT) || oneShotHere) return false;
        opts.log("agent", `The question can no longer be answered by default; it waits for you (${msg})`);
        setUnheld((ids) => new Set(ids).add(outcome.tool_use_id));
        return true;
    };
    // What the pane showed as answered or declined did not reach the agent: the question is open again. It waits for the
    // person, or the timer would send the same answer again and again. The pane may be gone by then; mounted again, it
    // reads the question from history, still open.
    const reopen = (toolUseId: string, nodes: ToolNode[]): void => {
        setAsked((seen) => new Map(seen).set(askedKey(toolUseId), false));
        dispatchIfRegistered(opts.blockId, { type: "StreamFlush", newNodes: [], updatedNodes: nodes, reopensQuestion: true }, "user");
    };
    // `opts.sendNote` never rejects: useAgentCommands.ts's `postToBackend` takes a refusal in, and keeps the note. That is
    // where a refused one is heard of (refused-send.ts), whenever it comes: a note held behind a turn is refused much later.
    const sendAsNote = (toolUseId: string, text: string, open: ToolNode[], done: ToolNode[], answers?: AskUserQuestionAnswer[]): void => {
        const show = (answered: boolean) => {
            if (!answered) return reopen(toolUseId, open);
            dispatchIfRegistered(opts.blockId, { type: "StreamFlush", newNodes: [], updatedNodes: done }, "user");
        };
        rememberAnswerNote(opts.blockId, { toolUseId, answers, show });
        void opts.sendNote(text, toolUseId);
    };
    return { mayAutoAnswer, holdBackDefault, reopen, sendAsNote };
}

export function useAgentQuestions(opts: UseAgentQuestionsOptions): UseAgentQuestionsResult {
    // Pending AskUserQuestion queue — every ToolNode in `awaiting_answer`,
    // oldest first. The question panel renders the head; Submit transitions
    // the node and delivers the answer to the agent CLI as a tool_result.
    const pendingQuestions = (): ToolNode[] => {
        const docs = opts.getDocument();
        const out: ToolNode[] = [];
        for (const n of docs) {
            if (n.type === "tool" && n.status === "awaiting_answer" && n.question) out.push(n);
        }
        return out;
    };

    const { mayAutoAnswer, holdBackDefault, reopen, sendAsNote } = useAskedQuestions(opts, pendingQuestions);

    // Play the waiting-ambient tone when an AskUserQuestion panel is active
    // (agent blocked waiting for the user to pick an option). Stop it when
    // all questions are answered or the pane closes.
    let waitingToneActive = false;
    // The swarm row says "Waiting for you" while a question is pending
    // (store/swarm-line.ts), so the state is kept in block meta, where the swarm
    // can read it for panes that are not mounted. `null` removes the key.
    //
    // It is written on the edges and reconciled on mount, and deliberately NOT
    // cleared on unmount: a tab switch unmounts the pane while the question is
    // still pending (ReAgent P1 on #4234). A flag that outlives a crash is
    // harmless because the swarm honours it only for an agent with a turn in
    // flight, and the session-end clear (useBlockActivity) removes it too.
    createEffect(on(pendingQuestions, (qs, prevQs) => {
        const hadAny = (prevQs?.length ?? 0) > 0;
        const hasAny = qs.length > 0;
        if (hasAny && !hadAny) {
            waitingToneActive = true;
            startWaitingForYou(opts.blockId, "question", qs[0]?.question?.questions?.[0]?.question, {
                questionCount: qs[0]?.question?.questions?.length,
                // While the pane is unmounted (a tab switch) its document is
                // unregistered and reads empty, which isn't an answer: it
                // still waits until the pane is deleted or mounts again.
                stillWaiting: () => getPaneModel(opts.blockId) === null || pendingQuestions().length > 0,
            });
            syncAwaitingUser(opts.blockId);
        } else if (!hasAny && hadAny) {
            waitingToneActive = false;
            endWaitingForYou(opts.blockId, "question", "submitted");
            // Still true if a tool permission waits too.
            syncAwaitingUser(opts.blockId);
        } else if (!hasAny && prevQs === undefined) {
            // First run at mount with nothing pending: a `true` left in the block
            // meta from before (the question was answered while this pane was not
            // mounted) is stale, and nothing else would clear it.
            if (MOS.getMuxObjectAtom<Block>(`block:${opts.blockId}`)()?.meta?.[META_AWAITING_USER] && !isAgentWaitingForYou(opts.blockId)) {
                syncAwaitingUser(opts.blockId);
            }
        }
    }));
    // An unmount isn't the end of the wait: a tab switch unmounts the pane
    // while its question is still pending, and the tone should keep asking.
    // The registry ends it when the question is no longer pending or the
    // pane is deleted (stillWaiting above), mounted or not; a pane that
    // mounts again keeps the one entry.
    onCleanup(() => {
        waitingToneActive = false;
    });

    // AskUserQuestion answer handler.
    const handleAnswer = (outcome: AnswerOutcome) => {
        forgetEarlierAnswer(opts.blockId, outcome.tool_use_id);
        // Optimistic transition: flip the node out of awaiting_answer so the
        // panel dismisses immediately. We snapshot the original node(s) so a
        // failed delivery can roll the transition back.
        const originals: ToolNode[] = [];
        const updated: ToolNode[] = [];
        for (const n of opts.getDocument()) {
            if (n.type !== "tool" || n.status !== "awaiting_answer") continue;
            if (n.question?.tool_use_id !== outcome.tool_use_id) continue;
            originals.push(n);
            updated.push(answeredNode(n, outcome));
        }
        const applyDoc = (nodes: ToolNode[]) => {
            if (nodes.length > 0) {
                dispatchDoc(opts.blockId, { type: "StreamFlush", newNodes: [], updatedNodes: nodes }, "user");
            }
        };
        applyDoc(updated);

        // Phase 1 path: persistent (host) agents speak the control protocol, so
        // the answer is delivered as a control_response (updatedInput.answers)
        // that resumes the turn the CLI parked on the can_use_tool request.
        void RpcApi.AgentAnswerCommand(TabRpcClient, {
            blockid: opts.blockId,
            tool_use_id: outcome.tool_use_id,
            answers: outcome.answers_map,
        }).catch((err: unknown) => {
            const msg = String(err);
            // Phase 2 fallback: deliver as a normal follow-up turn instead of
            // just rolling back — the agent resumes the session and
            // continues from the question with the answer as context.
            // Originally gated on UNSUPPORTED_CONTROLLER only (one-shot /
            // container agents, which have no live stdin at all), but a
            // PERSISTENT agent hits the identical "control protocol can't
            // deliver this" shape whenever its `pending_questions` map
            // doesn't have this tool_use_id — which is ALWAYS true after a
            // pane close/reopen (or any process respawn): a fresh
            // PersistentSubprocessController starts with an empty map, even
            // though the persisted transcript still shows the question as
            // the tail node (scrubOrphanedInProgress deliberately preserves
            // it as "may still be answerable"). That backend error
            // ("no pending AskUserQuestion for tool_use_id …") doesn't match
            // UNSUPPORTED_CONTROLLER, so it used to fall straight to
            // rollback — reproducing the exact "flicker and revert" bug
            // whenever a question survives a reopen. Widened to the
            // SAFE_TO_RETRY_VIA_FOLLOWUP allowlist (module-level, see its own
            // comment) rather than "any failure": those specific backend
            // error shapes structurally guarantee the control_response was
            // never sent, so retrying via the follow-up path can't
            // duplicate-deliver. An unrecognized error (including an
            // RPC-engine-level timeout, where the handler could have
            // succeeded server-side even though the client sees a failure —
            // reagent P2) falls through to the original conservative
            // rollback instead of guessing. The follow-up path also
            // auto-spawns/resumes a dead process if needed (send_message's
            // existing contract), so it self-heals a genuinely dead process
            // too, not just the stale-in-memory-record case. See
            // docs/reports/REPORT_WORKING_STATE_REGRESSION_AND_STUCK_QUESTION_PANEL_2026_07_27.md §2.7/§2.8.
            if (SAFE_TO_RETRY_VIA_FOLLOWUP.some((marker) => msg.includes(marker))) {
                if (holdBackDefault(outcome, msg)) return reopen(outcome.tool_use_id, originals);
                opts.log("agent", `Delivering AskUserQuestion answer as a follow-up message (${msg})`);
                // `opts.sendNote` never rejects: useAgentCommands.ts's
                // `postToBackend` takes a refusal in, and keeps the note. That is
                // where a refused answer is heard of (refused-send.ts), whenever
                // it comes: a note held behind a turn is refused much later.
                sendAsNote(outcome.tool_use_id, answerNote(outcome), originals, updated, outcome.answers);
                return;
            }
            // Unrecognized failure (e.g. an RPC-engine timeout) — the
            // control-protocol send may or may not have actually landed, so
            // don't guess. Roll back so the panel re-surfaces rather than
            // falsely showing "answered" while risking a duplicate delivery.
            opts.log("error", `agent.answer failed: ${msg}`);
            // What the person picked and typed is still there; a default the timer filled in is not theirs.
            if (outcome.autoFilledCount === 0) fillInAgain(opts.blockId, outcome.tool_use_id, outcome.answers);
            reopen(outcome.tool_use_id, originals);
        });
    };

    // AskUserQuestion CANCEL handler — a real protocol-level decline (Cancel
    // button / Escape in AgentQuestionPanel.tsx), not the old UI-only "Answer
    // later" minimize. Mirrors handleAnswer's optimistic-transition +
    // SAFE_TO_RETRY_VIA_FOLLOWUP fallback shape; the differences are just
    // what a decline carries: no answers_map/answer_text, and the resolved
    // node lands on status "denied" (already a full first-class ToolNode
    // status — icon, fail-terminal auto-collapse, STATUS_LABEL — reused here
    // rather than adding a new one) instead of "success".
    const handleCancel = (toolUseId: string) => {
        forgetEarlierAnswer(opts.blockId, toolUseId);
        const originals: ToolNode[] = [];
        const updated: ToolNode[] = [];
        for (const n of opts.getDocument()) {
            if (n.type !== "tool" || n.status !== "awaiting_answer") continue;
            if (n.question?.tool_use_id !== toolUseId) continue;
            originals.push(n);
            // Same extraction as handleAnswer — the original prompt(s) as
            // plain text BEFORE `question` is cleared, so AnsweredQuestionMessage
            // can still show what was asked even though it wasn't answered.
            const questionText = n.question?.questions.map((q) => q.question).join("\n\n");
            updated.push({
                ...n,
                status: "denied",
                question: undefined,
                summary: "🚫 Cancelled — no answer provided",
                questionText,
                // answerText intentionally left unset: there is no answer, and
                // ToolBlock's isAnsweredQuestion() gate keys off answerText !=
                // null specifically to distinguish "really answered" from
                // everything else — leaving it undefined is what keeps a
                // cancelled question out of that path and into the sibling
                // isCancelledQuestion() one instead.
            });
        }
        const applyDoc = (nodes: ToolNode[]) => {
            if (nodes.length > 0) {
                dispatchDoc(opts.blockId, { type: "StreamFlush", newNodes: [], updatedNodes: nodes }, "user");
            }
        };
        applyDoc(updated);

        void RpcApi.AgentCancelCommand(TabRpcClient, {
            blockid: opts.blockId,
            tool_use_id: toolUseId,
        }).catch((err: unknown) => {
            const msg = String(err);
            if (SAFE_TO_RETRY_VIA_FOLLOWUP.some((marker) => msg.includes(marker))) {
                opts.log("agent", `Delivering AskUserQuestion cancel as a follow-up message (${msg})`);
                sendAsNote(toolUseId, `[AgentMux] ${CANCEL_FALLBACK_MESSAGE}`, originals, updated);
                return;
            }
            opts.log("error", `agent.cancel failed: ${msg}`);
            reopen(toolUseId, originals);
        });
    };

    // After history has loaded: a wait still registered from before this
    // mount, for a question no longer pending (it was cancelled while the
    // pane was unmounted), ends. Not at mount itself: the document is empty
    // until history replays, and ending then would resolve the notification
    // for a question that's still there.
    const reconcileWaiting = () => {
        if (pendingQuestions().length === 0) endWaitingForYou(opts.blockId, "question", "submitted");
    };
    reconcileWhenHistoryLoads(opts.blockId, reconcileWaiting);

    return { pendingQuestions, handleAnswer, handleCancel, mayAutoAnswer };
}
