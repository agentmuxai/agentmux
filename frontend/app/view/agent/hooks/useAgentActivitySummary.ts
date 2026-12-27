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

interface PendingTitleRequest {
    wordTarget: number;
    userMessage: string;
    activity: string[] | undefined;
    turn: number;
    refresh: boolean;
}

interface BaselineMeta {
    lastPrompt: unknown;
    lastPromptAt: unknown;
    humanTurns: unknown;
}

export function useAgentActivitySummary(opts: UseAgentActivitySummaryOptions): void {
    const { blockId, turnPhase, getRootWidth } = opts;

    let pendingTitleRequest: PendingTitleRequest | null = null;
    let pendingRollback: BaselineMeta | null = null;
    let capturedBaseline: BaselineMeta | null = null;
    let writeInFlight: Promise<unknown> = Promise.resolve();

    const performRollback = () => {
        if (!pendingRollback) return;
        const rollback = pendingRollback;
        pendingRollback = null;
        pendingTitleRequest = null;
        rewindHumanTurns(blockId, rollback.humanTurns);
        // Let the rollback wait for any in-flight write to land first so order is preserved.
        const doRollback = () =>
            ObjectService.UpdateObjectMeta(makeORef("block", blockId), {
                [META_HUMAN_TURNS]: rollback.humanTurns,
                [META_LAST_PROMPT]: rollback.lastPrompt,
                [META_LAST_PROMPT_AT]: rollback.lastPromptAt,
            } as any);
        writeInFlight = writeInFlight.then(doRollback, doRollback);
        fireAndForget(() => writeInFlight);
    };

    // Roll back only on a failed start ("turn-start-failed" event emitted by reducer).
    // Idle is also reached by TurnReset, useBlockActivity session end, etc., which must not
    // bring an old conversation's line back.
    const removeListener = addEventListener((evBlockId, event) => {
        if (evBlockId !== blockId) return;
        if (event.type === "turn-start-failed") {
            performRollback();
        }
    });
    onCleanup(removeListener);

    // `defer: true` — skip the run at mount. A freshly-opened pane whose
    // live turnPhase happens to already be Submitting (e.g. reattaching
    // mid-turn) shouldn't immediately fire; the next genuine submission will.
    createEffect(on(turnPhase, (phase) => {
        if (phase.kind === "Idle") {
            // Any transition to Idle that was NOT turn-start-failed (e.g. TurnReset)
            // drops the kept values so the line stays cleared.
            pendingTitleRequest = null;
            queueMicrotask(() => {
                pendingRollback = null;
                capturedBaseline = null;
            });
            return;
        }

        if (phase.kind !== "Submitting") {
            // The phase left Submitting for a started one (Streaming, Done, Interrupting, Disconnected).
            // Fire any pending ambient title request now that the turn genuinely started.
            if (pendingTitleRequest) {
                const req = pendingTitleRequest;
                pendingTitleRequest = null;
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
            pendingRollback = null;
            capturedBaseline = null;
            return;
        }

        // A hidden turn (memory-reinjection-controller.ts) must never
        // reach an ambient LLM call whose result becomes the human-visible
        // pane title — reagentx P0 on PR #3502: this effect was forwarding
        // `pendingContent` unconditionally, regardless of source, which for
        // a hidden reinjection turn meant the full Global+Personal memory
        // bodies got sent to Haiku and could surface a summary of them in
        // the header. See TurnStart's `hidden` field doc comment
        // (agent-pane-state/types.ts) for why this is defense-in-depth on
        // top of, not instead of, never putting real content in
        // `pendingContent` for a hidden turn in the first place.
        // A hidden turn or startup message returns before kept values are touched.
        // Clear them so its failure cannot roll back an older message.
        if (phase.hidden || STARTUP_HEADING_RE.test(phase.pendingContent)) {
            pendingTitleRequest = null;
            pendingRollback = null;
            capturedBaseline = null;
            return;
        }

        const meta = MOS.getMuxObjectAtom<Block>(`block:${blockId}`)()?.meta;

        // Capture previous values before updating. If two refused messages happen
        // in a row, preserve the existing baseline from before the first refusal
        // so block meta latency doesn't treat the first refused words as the baseline.
        if (!capturedBaseline) {
            capturedBaseline = {
                lastPrompt: meta?.[META_LAST_PROMPT] ?? null,
                lastPromptAt: meta?.[META_LAST_PROMPT_AT] ?? null,
                humanTurns: meta?.[META_HUMAN_TURNS] ?? null,
            };
        }
        pendingRollback = capturedBaseline;

        // Remember what the user asked, for the swarm row's fallback line when no
        // generated title exists (store/swarm-line.ts). Only a message with a goal
        // in it is kept, so "u there" never overwrites the real one. Written now,
        // not after the model call, so it is there even if that call fails.
        const lastPrompt = lastPromptToStore(phase.pendingContent);
        // Count this human message, then decide whether it is a turn on which the
        // title is (re)computed: every message while there is no usable title, and
        // only turns 2, 5, 8, then every third once there is one
        // (store/title-schedule.ts). Read from block meta, not a local counter, so
        // a remount (tab switch) does not restart the schedule.
        const turn = nextHumanTurn(blockId, meta?.[META_HUMAN_TURNS]);
        const currentTitle = meta?.[META_TITLE];
        const hasTitle = typeof currentTitle === "string" && isUsableTitle(currentTitle);

        const writePromise = ObjectService.UpdateObjectMeta(makeORef("block", blockId), {
            [META_HUMAN_TURNS]: turn,
            ...(lastPrompt ? { [META_LAST_PROMPT]: lastPrompt, [META_LAST_PROMPT_AT]: Date.now() } : {}),
        } as any);
        writeInFlight = writeInFlight.then(() => writePromise, () => writePromise);
        fireAndForget(() => writeInFlight);

        // An aged title is judged afresh: the model is not shown it, so "still the same goal" is
        // not the easy answer (title-schedule.ts `isTitleAged`).
        const request = titleRequest(hasTitle, turn, isTitleAged(meta, turn, Date.now()));
        if (request === "none") {
            pendingTitleRequest = null;
            return;
        }
        const rootWidth = getRootWidth() ?? 400;
        const textWidth = Math.max(0, rootWidth - 280);
        const wordTarget = Math.max(5, Math.min(12, Math.floor(textWidth / 48)));

        // Remember the request at Submitting and send it when the phase leaves Submitting for a started one.
        pendingTitleRequest = {
            wordTarget,
            userMessage: phase.pendingContent,
            activity: opts.document && recentActivityEntries(opts.document()),
            turn,
            refresh: request === "refresh",
        };
    }, { defer: true }));
}
