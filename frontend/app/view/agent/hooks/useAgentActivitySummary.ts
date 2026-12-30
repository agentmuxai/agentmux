// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * useAgentActivitySummary — drives the session-goal title in the agent pane header.
 *
 * Prepares when a turn ENTERS `Submitting` — i.e. right when the user submits a
 * new message — and sends the ambient title model call when the phase leaves
 * `Submitting` for a started turn (e.g. `Streaming`), not on turn completion.
 * A message that fails to start (e.g. refused by AgentMux) reverts to `Idle`
 * via `TurnStartFailed` and never asks the title model for a summary.
 *
 * Sends that text, plus the CURRENTLY DISPLAYED title (already in block
 * meta), to the ambient model and asks it to maintain a stable,
 * PR-title-style summary of the session's OVERALL GOAL: it replies SKIP while
 * the current title still fits, and writes a new one only for a genuinely
 * new or expanded goal (`ambient::prompt::build_session_title_prompt`). This replaces the previous "what is currently being
 * worked on" per-turn micro-activity phrasing, which regenerated from a
 * blank slate every call and had no way to recognize "this is still the same
 * task." See docs/specs/SPEC_AMBIENT_PANE_TITLE_OVERALL_GOAL_TRACKING_2026_08_17.md.
 *
 * The backend stores the result in the `term:ambient_summary` block meta key
 * itself, keeping the current title unless the new one names a different goal
 * (`crates/srv-core/src/ambient/title.rs`, shared with its empty-title recovery).
 * agent-model.ts and swarm-model.ts read that key (preferring it over the free
 * `term:osc_title` signal — see
 * docs/specs/SPEC_AMBIENT_MODEL_CALLS_FRAMEWORK_2026_07_03.md §3.4).
 *
 * Word target is derived from pane width so narrow panes get ~5 words and wide
 * panes can accommodate up to 12.
 *
 * This call is routed through the backend's Ambient Model Call gateway
 * (`crate::ambient`), keyed by block_id, which cancels a call superseded by a
 * newer message. The gateway's per-block generation outlives this hook's mount
 * (a tab switch remounts it), so the wire `generation` is `Date.now()`, which
 * only increases, not a per-mount counter, which would restart lower than the
 * gateway's last one and be refused as stale.
 *
 * The summary is never cleared on our own — it persists across turns so the
 * header always shows the last known title. It's cleared elsewhere
 * (useBlockActivity.ts) when the underlying session ends.
 */

import { createEffect, on, onCleanup, type Accessor } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { makeORef } from "@/app/store/mos";
import { ObjectService } from "@/app/store/services";
import { fireAndForget } from "@/util/util";
import { AMBIENT_TITLE_PULL_TIMEOUT_MS } from "./ambient-rpc";
import { STARTUP_HEADING_RE } from "../stream-parser";
import { isUsableTitle } from "@/app/store/ambient-title";
import { lastPromptToStore, META_LAST_PROMPT, META_LAST_PROMPT_AT } from "@/app/store/swarm-line";
import { isTitleAged, META_HUMAN_TURNS, nextHumanTurn, rewindHumanTurns, titleRequest } from "@/app/store/title-schedule";
import { recentActivityEntries } from "../ambient-activity";
import type { DocumentNode } from "../../../agent-model/types";
import { MOS } from "@/app/store/global";
import type { TurnPhase } from "@/app/store/agent-pane-state/types";
import { META_TITLE } from "@/app/store/meta-keys";
import { addEventListener } from "@/app/store/agent-pane-state-store";

interface UseAgentActivitySummaryOptions {
    blockId: string;
    turnPhase: Accessor<TurnPhase>;
    getRootWidth: () => number | undefined;
    /** The pane's document. Its recent conversation is sent with the message (`ambient-activity.ts`),
     *  so a short status question in the middle of new work still names that work. */
    document?: Accessor<DocumentNode[]>;
}

export const TITLE_REQUEST_DELAY_MS = 2000;

interface PendingTitleRequest {
    wordTarget: number;
    userMessage: string;
    activity: string[] | undefined;
    turn: number;
    refresh: boolean;
    cancelled?: boolean;
}

interface BaselineMeta {
    lastPrompt: unknown;
    lastPromptAt: unknown;
    humanTurns: unknown;
}

interface BlockActivityState {
    pendingTitleRequest: PendingTitleRequest | null;
    titleTimer: ReturnType<typeof setTimeout> | null;
    pendingRollback: BaselineMeta | null;
    capturedBaseline: BaselineMeta | null;
    writeInFlight: Promise<unknown>;
    rollbackInFlight: boolean;
    acceptedMeta: BaselineMeta | null;
    submittedMeta: BaselineMeta | null;
}

const blockStates = new Map<string, BlockActivityState>();

function getBlockState(blockId: string): BlockActivityState {
    let s = blockStates.get(blockId);
    if (!s) {
        s = {
            pendingTitleRequest: null,
            titleTimer: null,
            pendingRollback: null,
            capturedBaseline: null,
            writeInFlight: Promise.resolve(),
            rollbackInFlight: false,
            acceptedMeta: null,
            submittedMeta: null,
        };
        blockStates.set(blockId, s);
    }
    return s;
}

let moduleListenerAttached = false;

/**
 * Clears cross-session cached activity state (acceptedMeta, submittedMeta, capturedBaseline)
 * on session end (ControllerStatus done / clearActivity).
 * Leaves in-flight title timers and pending rollbacks intact so short turns under per-turn
 * controllers (e.g. subprocess) or in-flight turn-start-failed rollbacks are not dropped.
 */
export function clearSessionActivityState(blockId: string): void {
    const s = blockStates.get(blockId);
    if (!s) return;
    s.capturedBaseline = null;
    s.submittedMeta = null;
    s.acceptedMeta = null;
}

export function resetBlockActivityState(blockId: string): void {
    const s = blockStates.get(blockId);
    if (!s) return;
    cancelPendingTitle(s);
    s.pendingRollback = null;
    s.capturedBaseline = null;
    s.submittedMeta = null;
    s.acceptedMeta = null;
}

function ensureModuleListener(): void {
    if (moduleListenerAttached) return;
    moduleListenerAttached = true;
    addEventListener((evBlockId, event) => {
        if (event.type === "turn-start-failed") {
            performRollback(evBlockId);
        } else if (event.type === "turn-reset") {
            resetBlockActivityState(evBlockId);
        }
    });
}

ensureModuleListener();

/** Direct rollback triggered from command failure paths independent of pane model lifecycle. */
export function rollbackAgentActivitySummary(blockId: string): void {
    performRollback(blockId);
}

function cancelPendingTitle(s: BlockActivityState): void {
    if (s.titleTimer != null) {
        clearTimeout(s.titleTimer);
        s.titleTimer = null;
    }
    if (s.pendingTitleRequest) {
        s.pendingTitleRequest.cancelled = true;
        s.pendingTitleRequest = null;
    }
}

/** Test helper — clear cached block states. */
export function __resetBlockActivityState(): void {
    for (const s of blockStates.values()) {
        cancelPendingTitle(s);
    }
    blockStates.clear();
    moduleListenerAttached = false;
    ensureModuleListener();
}

function isStartedTurn(phase: TurnPhase): boolean {
    if (phase.kind === "Idle" || phase.kind === "Submitting") return false;
    // A refusal that errored during Submitting (via FailureObserved before TurnStartFailed)
    // is not a started turn. Keep pending request and baseline until turn-start-failed arrives.
    if (phase.kind === "Done" && phase.outcome === "errored") return false;
    return true;
}

function sendPendingTitleRequest(blockId: string, req: PendingTitleRequest): void {
    RpcApi.AgentActivitySummaryCommand(
        TabRpcClient,
        {
            block_id: blockId,
            word_target: req.wordTarget,
            generation: Date.now(),
            user_message: req.userMessage,
            activity: req.activity,
            turn: req.turn,
            refresh: req.refresh,
        },
        { timeout: AMBIENT_TITLE_PULL_TIMEOUT_MS },
    ).catch(() => {});
}

function performRollback(blockId: string): void {
    const s = getBlockState(blockId);
    if (!s.pendingRollback) return;
    const rollback = s.pendingRollback;
    s.pendingRollback = null;
    s.submittedMeta = null;
    s.acceptedMeta = rollback;
    // Only cancel a pending title request if it was scheduled for the rolled-back turn
    // (or a turn after the rollback baseline). A scheduled request from an earlier
    // accepted turn that is still within its delay should be preserved.
    const rolledBackTurns = typeof rollback.humanTurns === "number" ? rollback.humanTurns : null;
    if (s.pendingTitleRequest && (rolledBackTurns == null || s.pendingTitleRequest.turn > rolledBackTurns)) {
        cancelPendingTitle(s);
    }
    rewindHumanTurns(blockId, rollback.humanTurns);
    s.rollbackInFlight = true;
    // Let the rollback wait for any in-flight write to land first so order is preserved.
    const doRollback = () =>
        ObjectService.UpdateObjectMeta(makeORef("block", blockId), {
            [META_HUMAN_TURNS]: rollback.humanTurns,
            [META_LAST_PROMPT]: rollback.lastPrompt,
            [META_LAST_PROMPT_AT]: rollback.lastPromptAt,
        } as any).finally(() => {
            s.rollbackInFlight = false;
            // Clear captured baseline once rollback lands, provided no new message
            // has entered Submitting and grabbed this baseline as its own pendingRollback.
            if (!s.pendingRollback) {
                s.capturedBaseline = null;
            }
        });
    s.writeInFlight = s.writeInFlight.then(doRollback, doRollback);
    fireAndForget(() => s.writeInFlight);
}

function captureRollbackBaseline(state: BlockActivityState, meta: Record<string, unknown> | undefined): BaselineMeta {
    if (!state.rollbackInFlight) {
        state.capturedBaseline = null;
    }
    const fromMetaTurns = typeof meta?.[META_HUMAN_TURNS] === "number" ? meta[META_HUMAN_TURNS] : 0;
    const fromAcceptedTurns = typeof state.acceptedMeta?.humanTurns === "number" ? state.acceptedMeta.humanTurns : 0;
    const fromBaselineTurns = typeof state.capturedBaseline?.humanTurns === "number" ? state.capturedBaseline.humanTurns : 0;

    if (!state.capturedBaseline || fromAcceptedTurns > fromBaselineTurns) {
        state.capturedBaseline = (state.acceptedMeta && fromAcceptedTurns >= fromMetaTurns)
            ? state.acceptedMeta
            : {
                lastPrompt: meta?.[META_LAST_PROMPT] ?? null,
                lastPromptAt: meta?.[META_LAST_PROMPT_AT] ?? null,
                humanTurns: meta?.[META_HUMAN_TURNS] ?? null,
            };
    }
    return state.capturedBaseline;
}

function writeSubmittedMetadata(
    blockId: string,
    state: BlockActivityState,
    turn: number,
    lastPrompt: string | null,
): void {
    const doWrite = () =>
        ObjectService.UpdateObjectMeta(makeORef("block", blockId), {
            [META_HUMAN_TURNS]: turn,
            ...(lastPrompt ? { [META_LAST_PROMPT]: lastPrompt, [META_LAST_PROMPT_AT]: Date.now() } : {}),
        } as any);
    if (state.rollbackInFlight) {
        state.writeInFlight = state.writeInFlight.then(doWrite, doWrite);
    } else {
        state.writeInFlight = doWrite();
    }
    fireAndForget(() => state.writeInFlight);
}

function handleSubmit(
    blockId: string,
    state: BlockActivityState,
    phase: Extract<TurnPhase, { kind: "Submitting" }>,
    getRootWidth: () => number | undefined,
    document?: Accessor<DocumentNode[]>,
): void {
    // A pending title request from an earlier turn that was never scheduled (e.g. the turn
    // timed out or errored in Submitting before starting) must be cancelled by the next submission.
    // If a request was scheduled and its delay timer is still running, keep it.
    if (state.titleTimer == null) {
        cancelPendingTitle(state);
    }

    // Hidden turns (memory reinjection, PR #3502) and startup messages must never
    // reach the ambient model or roll back human-visible pane metadata.
    // They must not cancel a pending title request from an earlier accepted turn.
    if (phase.hidden || STARTUP_HEADING_RE.test(phase.pendingContent)) {
        state.pendingRollback = null;
        state.capturedBaseline = null;
        state.submittedMeta = null;
        return;
    }

    const meta = MOS.getMuxObjectAtom<Block>(`block:${blockId}`)()?.meta;

    // Capture previous values before updating. If two refused messages happen
    // in a row, preserve the existing baseline from before the first refusal
    // so block meta latency doesn't treat the first refused words as the baseline.
    // If a later message was accepted, advance baseline to the accepted message.
    const baseline = captureRollbackBaseline(state, meta);
    state.pendingRollback = baseline;

    // Remember what the user asked, for the swarm row's fallback line when no
    // generated title exists (store/swarm-line.ts). Only a message with a goal
    // in it is kept, so "u there" never overwrites the real one. Written now,
    // not after the model call, so it is there even if that call fails.
    const lastPrompt = lastPromptToStore(phase.pendingContent);
    // Count this human message, then decide whether it is a turn on which the
    // title is (re)computed: every message while there is no usable title, and
    // only turns 2, 5, 8, then every third once there is one
    // (store/title-schedule.ts). Read from block meta, not a local counter, so
    // a remount (tab switch) does not restart the schedule. Using the captured
    // baseline count prevents an un-rolled-back optimistic count in block meta
    // from inflating the turn count while a rollback is in flight.
    const turn = nextHumanTurn(blockId, baseline.humanTurns);
    const currentTitle = meta?.[META_TITLE];
    const hasTitle = typeof currentTitle === "string" && isUsableTitle(currentTitle);

    state.submittedMeta = {
        lastPrompt: lastPrompt ?? baseline.lastPrompt,
        lastPromptAt: lastPrompt ? Date.now() : baseline.lastPromptAt,
        humanTurns: turn,
    };

    writeSubmittedMetadata(blockId, state, turn, lastPrompt);

    // An aged title is judged afresh: the model is not shown it, so "still the same goal" is
    // not the easy answer (title-schedule.ts `isTitleAged`).
    const request = titleRequest(hasTitle, turn, isTitleAged(meta, turn, Date.now()));
    if (request === "none") {
        return;
    }

    cancelPendingTitle(state);
    const rootWidth = getRootWidth() ?? 400;
    const textWidth = Math.max(0, rootWidth - 280);
    const wordTarget = Math.max(5, Math.min(12, Math.floor(textWidth / 48)));

    // Remember the request at Submitting and send it when the phase leaves Submitting for a started one.
    state.pendingTitleRequest = {
        wordTarget,
        userMessage: phase.pendingContent,
        activity: document && recentActivityEntries(document()),
        turn,
        refresh: request === "refresh",
    };
}

function schedulePendingTitleRequest(blockId: string, s: BlockActivityState): void {
    if (!s.pendingTitleRequest || s.titleTimer != null) return;
    const req = s.pendingTitleRequest;
    s.titleTimer = setTimeout(() => {
        s.titleTimer = null;
        if (s.pendingTitleRequest === req && !req.cancelled) {
            s.pendingTitleRequest = null;
            sendPendingTitleRequest(blockId, req);
        }
    }, TITLE_REQUEST_DELAY_MS);
}

export function useAgentActivitySummary(opts: UseAgentActivitySummaryOptions): void {
    const { blockId, turnPhase, getRootWidth } = opts;
    const state = getBlockState(blockId);
    ensureModuleListener();

    // If the pane was remounted (e.g. tab switch) after the turn already started or settled,
    // ensure the pending title request is scheduled if not already running.
    const initialPhase = turnPhase();
    if (initialPhase.kind !== "Submitting" && state.pendingTitleRequest && state.titleTimer == null) {
        schedulePendingTitleRequest(blockId, state);
    }

    // `defer: true` — skip the run at mount. A freshly-opened pane whose
    // live turnPhase happens to already be Submitting (e.g. reattaching
    // mid-turn) shouldn't immediately fire; the next genuine submission will.
    createEffect(on(turnPhase, (phase) => {
        if (phase.kind === "Idle") {
            if (state.submittedMeta) {
                state.acceptedMeta = state.submittedMeta;
            }
            // Any transition to Idle that was NOT turn-start-failed (e.g. normal turn completion)
            // drops the kept baseline so the line stays unless a rollback was in flight.
            // Do NOT cancel pending title here: short turns can settle to Idle within the 2s delay.
            queueMicrotask(() => {
                state.pendingRollback = null;
                if (!state.rollbackInFlight) {
                    state.capturedBaseline = null;
                }
            });
            return;
        }

        if (phase.kind === "Submitting") {
            handleSubmit(blockId, state, phase, getRootWidth, opts.document);
            return;
        }

        // If this is Done.errored before starting, it's a refusal error: wait for turn-start-failed.
        if (phase.kind === "Done" && phase.outcome === "errored") {
            return;
        }

        // Phase is a started turn (Streaming, Interrupting, Disconnected, or Done with outcome !== "errored").
        // Keep pendingRollback so TurnStartFailed always rolls back even if a refusal frame already promoted
        // the phase to Streaming/Done. Hold title request for a short cancellable delay (TITLE_REQUEST_DELAY_MS)
        // so TurnStartFailed arriving from an async send failure can cancel it.
        if (isStartedTurn(phase)) {
            if (state.submittedMeta) {
                state.acceptedMeta = state.submittedMeta;
            }
            schedulePendingTitleRequest(blockId, state);
        }
    }, { defer: true }));
}
