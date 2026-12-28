// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * useNextPromptSuggestion — ghost-text "predicted next user message" in the
 * agent pane composer.
 *
 * Mirrors Claude Code CLI's own feature (a dimmed suggestion in the empty
 * input, Tab accepts it). From CLI 2.1.354, print and SDK mode can emit that
 * suggestion when launched with `--prompt-suggestions` and
 * `CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true` (`--output-format stream-json`
 * and `--verbose`). The first turn emits none. A later line can arrive after
 * the result, so this hook waits five seconds before asking the ambient
 * model, and drops a line that arrives after its own suggestion is shown.
 * When suggestions are off, it does not ask. An older CLI, or a turn that
 * emits none, still uses the ambient call. See
 * docs/specs/SPEC_AMBIENT_GHOST_TEXT_NEXT_PROMPT_2026_07_03.md.
 *
 * Fires exactly once per genuine, backend-confirmed turn completion — see
 * `turnJustEndedAtom` below, NOT on `TurnPhase.kind === "Done"` (mirrors
 * useAgentActivitySummary.ts's identical fix — see that module's doc
 * comment and docs/specs/REPORT_AMBIENT_SUMMARY_OVERTRIGGER_2026_07_20.md
 * for the full diagnosis of why `Done` over-triggers). Sends the pane's recent
 * conversation (`ambient-activity.ts`) to the ambient model and asks for a
 * short next user message. The result is written to `term:next_prompt_suggestion`
 * block meta, which the composer reads as ghost text (dimmed, shown only
 * while the input is empty; Tab accepts it into the real input). Typing
 * over it, or accepting it and then deleting the text, does NOT dismiss it
 * from block meta — the composer just stops rendering it while non-empty
 * (native `<textarea placeholder>` behavior) and shows it again once the
 * box is empty, per
 * docs/specs/SPEC_NEXT_PROMPT_SUGGESTION_RESTORE_ON_CLEAR_2026_08_10.md —
 * see AgentFooter.tsx's placeholder precedence comment.
 *
 * Every write to `term:next_prompt_suggestion` FROM THIS FILE (a fresh
 * suggestion, or guard 1's clear) is paired with a bump to
 * `term:next_prompt_suggestion_gen` (`suggestionGenCounter` below, a
 * monotonic counter) via `writeSuggestionMeta` — AgentFooter.tsx masks a
 * *specific write*, not a specific text value, when it snapshots this pair
 * at send time (§9/§10 of that spec). Text-value comparison alone has a
 * real collision: if a later turn's genuinely fresh suggestion happens to
 * be the exact same string as the one masked at the previous send (a
 * plausible repeat, e.g. "Run the tests"), value-equality would suppress a
 * legitimate current suggestion until the next send. The generation
 * counter can't collide that way — reagentx P1 on #2515.
 *
 * One exception: guard 4's clear (below) is NOT a write from this file —
 * `useBlockActivity.ts`'s `clearActivity` writes
 * `term:next_prompt_suggestion: null` directly, alongside its own
 * `term:osc_title`/`term:ambient_summary` clears, bypassing
 * `writeSuggestionMeta` and never touching the gen key. Harmless today only
 * because the resulting `null` is falsy and short-circuits
 * `AgentFooter.tsx`'s `suggestion && ...` check before the gen comparison
 * is ever reached — not because the invariant above actually holds for
 * that path. Flagged, not fixed: routing guard 4 through this file's
 * counter would need exporting it across a module boundary that was
 * deliberately kept separate (module doc below, guard 4: "NOT by this
 * hook... one ControllerStatus subscription per pane") for a benefit that
 * doesn't exist today — reagentx P2 on #2515 (second re-review).
 *
 * What it is built from: the person's own requests only (`personRequests`: their last message and a
 * few earlier ones) and the pane's running goal line, which srv reads from the block. Never the
 * assistant's words, a jekt or a note: built from those it offered things nobody had asked about.
 * `activity` still goes with the request, for the one check that needs the whole conversation
 * (did the turn end on a question). `previous` reports how the last suggestion ended
 * (`next-prompt-feedback.ts`), for the counts beside the call outcomes.
 *
 * Unlike the read-only activity summary (which persists across turns), a
 * stale suggestion here is a correctness bug, not a cosmetic one — it can
 * put words in the user's mouth. Four independent guards:
 *   1. Cleared the instant a new turn starts, including one that goes straight
 *      to Streaming — a suggestion from turn N is meaningless (and misleading)
 *      once turn N+1 has begun.
 *      `term:ambient_summary` deliberately persists across turns; this key
 *      deliberately does not. A hidden memory-reinjection turn is exempt: it is
 *      not the user's turn N+1, so the suggestion on screen is still the right
 *      one. A catch-up turn is not exempt (its reply is followed by a new one).
 *   2. `activeTurnId !== myTurnId` at write time — a newer turn has already
 *      started (same belt-and-suspenders pattern as
 *      useAgentActivitySummary.ts, on top of the backend gateway's own
 *      cancellation).
 *   3. `!opts.isComposerEmpty()` at write time — the user has started typing
 *      their own message since this request was issued. Checked when the
 *      response arrives (not just "was the composer empty when we sent the
 *      request") specifically to close the race where the RPC resolves
 *      *after* the user already typed something: without this check, a late
 *      response could silently overwrite what the user is actively typing.
 *      This is the only guard against that race — AgentFooter.tsx's
 *      `handleInput` does NOT also clear the suggestion on typing (it used
 *      to; that was removed as redundant with this guard and was itself the
 *      cause of a bug — see
 *      docs/specs/SPEC_NEXT_PROMPT_SUGGESTION_RESTORE_ON_CLEAR_2026_08_10.md).
 *   4. Cleared on session end (process exit) — but NOT by this hook.
 *      useBlockActivity.ts's `clearActivity` owns that transition (it
 *      already clears `term:osc_title`/`term:ambient_summary` there) and
 *      clears this key too, so a suggestion from a finished session can't
 *      persist into a brand-new session started in the same pane. Don't
 *      duplicate that listener here — one `ControllerStatus` subscription
 *      per pane for this purpose is enough.
 *
 * Before any of these, `shouldRequestSuggestion` skips the call itself when
 * the user is already typing or the turn failed or was stopped, and the
 * backend skips it when the turn ended waiting for the user. See
 * docs/reports/REPORT_AMBIENT_FRAMEWORK_REASSESSMENT_2026_10_08.md section 6.2.
 */

import { createEffect, on, type Accessor } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { makeORef } from "@/app/store/mos";
import { ObjectService } from "@/app/store/services";
import { fireAndForget } from "@/util/util";
import { AMBIENT_PULL_TIMEOUT_MS } from "./ambient-rpc";
import { hasPendingStreamFlushForBlock } from "../stream-scheduler";
import { personRequests, recentActivityEntries } from "../ambient-activity";
import { noteSuggestionCleared, noteSuggestionEnded, noteSuggestionShown, takeUnreportedEnding } from "./next-prompt-feedback";
import { CATCH_UP_TURN_PLACEHOLDER_CONTENT } from "../memory-reinjection-controller";
import type { DocumentNode } from "../../../agent-model/types";
import type { TurnPhase } from "@/app/store/agent-pane-state/types";
import { META_SUGGESTION, META_SUGGESTION_GEN } from "@/app/store/meta-keys";
import { beginCliSuggestionTurn, cliCandidateForTurn, cliSuggestionsArmed, closeCliPromptSuggestion, takeCliPromptSuggestion } from "./cli-prompt-suggestion";
import { promptSuggestionsWanted } from "../prompt-suggestions";

interface UseNextPromptSuggestionOptions {
    blockId: string;
    turnPhase: Accessor<TurnPhase>;
    /** See useAgentActivitySummary.ts's identically-named option for what
     *  this is and why it replaces a `TurnPhase.kind === "Done"` trigger. */
    turnJustEndedAtom: Accessor<number>;
    /** Checked at write time — see the module doc comment, guard 3. */
    isComposerEmpty: () => boolean;
    /** The pane's document. Its recent conversation is sent with the request
     *  (`ambient-activity.ts`), so the server need not read it back from the
     *  output file, which it can parse only for Claude. */
    document?: Accessor<DocumentNode[]>;
}

// Shared across every pane's hook instance — module-level, not per-mount.
// Doesn't need to be scoped per block: a strictly-increasing counter is
// still strictly increasing (and still unique per write) when shared, and
// sharing it avoids per-instance bookkeeping for no benefit — AgentFooter.tsx
// only ever compares one block's own gen against its own earlier snapshot,
// never across blocks.
let suggestionGenCounter = 0;

function writeSuggestionMeta(blockId: string, suggestion: string | null): void {
    if (suggestion) noteSuggestionShown(blockId);
    fireAndForget(() =>
        ObjectService.UpdateObjectMeta(makeORef("block", blockId), {
            [META_SUGGESTION]: suggestion,
            [META_SUGGESTION_GEN]: ++suggestionGenCounter,
        } as any)
    );
}

function clearSuggestion(blockId: string): void {
    noteSuggestionCleared(blockId);
    writeSuggestionMeta(blockId, null);
}

/**
 * Whether `phase` rules out continuing the turn: it failed, was stopped, or is
 * being stopped. A stop's `Interrupting` can still be the phase when the
 * backend's turn-end edge arrives (#4476). `Idle` and `Streaming` don't rule it
 * out: the edge can also arrive before `TurnEnd`.
 */
function turnWasCutShort(phase: TurnPhase): boolean {
    return phase.kind === "Interrupting" || (phase.kind === "Done" && phase.outcome !== "completed");
}

/**
 * Whether a turn's end is worth a suggestion call. Not while the user is already
 * typing: the reply would be thrown away by guard 3 anyway, after being paid for.
 * Not after a turn that failed or was stopped: there is no finished work to
 * continue. The backend makes the remaining checks that need the transcript
 * (`digest::TurnEnding`).
 */
export function shouldRequestSuggestion(phase: TurnPhase, composerEmpty: boolean): boolean {
    return composerEmpty && !turnWasCutShort(phase);
}

/** How long to wait, after the backend's turn-end edge, for the pane to catch up. */
const SETTLE_TIMEOUT_MS = 2_000;
const SETTLE_POLL_MS = 50;

/**
 * Resolves once the turn's end has reached the pane: the phase is `Done` and no
 * stream flush is waiting for the block. The backend's turn-end edge can arrive
 * before the final reply's nodes are in the document (they wait in the flush
 * queue, and the result line follows the edge), so activity taken at the edge
 * can end at the user's message and read as "not answered yet" (#4506). Gives up
 * after `SETTLE_TIMEOUT_MS`, or as soon as `isCurrent` turns false.
 */
function waitForTurnToSettle(blockId: string, turnPhase: Accessor<TurnPhase>, isCurrent: () => boolean): Promise<void> {
    const started = Date.now();
    return new Promise((resolve) => {
        const check = (): void => {
            const settled = turnPhase().kind === "Done" && !hasPendingStreamFlushForBlock(blockId);
            if (settled || !isCurrent() || Date.now() - started >= SETTLE_TIMEOUT_MS) resolve();
            else setTimeout(check, SETTLE_POLL_MS);
        };
        check();
    });
}

interface SuggestionTurn {
    lastTurnWasHidden: boolean;
    nextStreamIsNewTurn: boolean;
    slotOpen: boolean;
}

/**
 * A visible turn opens the suggestion slot once. Submitting always starts a
 * new one. Streaming opens one only when this turn has not already, including
 * a turn that never passed through Submitting. A hidden turn opens nothing.
 * Done, Idle and Interrupting leave the hidden flag for the turn's end.
 */
function suggestionTurnAfter(phase: TurnPhase, turn: SuggestionTurn): SuggestionTurn & { open: boolean } {
    if (phase.kind === "Submitting") {
        const hidden = phase.hidden === true && phase.pendingContent !== CATCH_UP_TURN_PLACEHOLDER_CONTENT;
        return { lastTurnWasHidden: hidden, nextStreamIsNewTurn: false, slotOpen: !hidden, open: !hidden };
    }
    if (phase.kind === "Streaming") {
        if (turn.nextStreamIsNewTurn) {
            return { lastTurnWasHidden: false, nextStreamIsNewTurn: false, slotOpen: true, open: true };
        }
        if (turn.lastTurnWasHidden || turn.slotOpen) return { ...turn, open: false };
        return { ...turn, slotOpen: true, open: true };
    }
    if (phase.kind === "Done" || phase.kind === "Idle" || phase.kind === "Interrupting") {
        return { ...turn, nextStreamIsNewTurn: true, slotOpen: false, open: false };
    }
    return { ...turn, open: false };
}

export function useNextPromptSuggestion(opts: UseNextPromptSuggestionOptions): void {
    const { blockId, turnPhase, turnJustEndedAtom, isComposerEmpty } = opts;

    // Scoped to this mount — see useAgentActivitySummary.ts's doc comment for
    // why the wire `generation` is Date.now() instead of this counter.
    let activeTurnId = 0;
    // lastTurnWasHidden is read when the turn ends. Done does not clear it:
    // a hidden reinjection asks for nothing (#3502).
    const turn = { lastTurnWasHidden: false, nextStreamIsNewTurn: true, slotOpen: false };

    createEffect(on(turnPhase, (phase) => {
        const next = suggestionTurnAfter(phase, turn);
        turn.lastTurnWasHidden = next.lastTurnWasHidden;
        turn.nextStreamIsNewTurn = next.nextStreamIsNewTurn;
        turn.slotOpen = next.slotOpen;
        if (!next.open) return;
        activeTurnId++;
        noteSuggestionEnded(blockId); // taken with Tab, or dismissed: counted with the next request
        clearSuggestion(blockId); // guard 1 — see module doc comment
        beginCliSuggestionTurn(blockId);
    }));

    // `defer: true` — skip the run at mount, same reasoning as
    // useAgentActivitySummary.ts.
    createEffect(on(turnJustEndedAtom, () => {
        if (turn.lastTurnWasHidden) return; // a hidden reinjection is not a turn to continue
        if (!shouldRequestSuggestion(turnPhase(), isComposerEmpty())) return;
        const myTurnId = activeTurnId;
        const isCurrent = () => activeTurnId === myTurnId;

        void waitForTurnToSettle(blockId, turnPhase, isCurrent).then(() => {
            // Checked again now that the outcome and the composer have had time to change.
            if (!isCurrent() || !shouldRequestSuggestion(turnPhase(), isComposerEmpty())) return;
            // Off: drop a CLI line too, and do not ask for ours.
            if (!promptSuggestionsWanted()) {
                closeCliPromptSuggestion(blockId);
                return;
            }
            const noted = takeCliPromptSuggestion(blockId);
            // No CLI line, and this launch did not ask for one: ours, with no extra wait.
            if (noted || !cliSuggestionsArmed(blockId)) {
                closeCliPromptSuggestion(blockId);
                requestSuggestion(myTurnId, noted);
                return;
            }
            void cliCandidateForTurn(blockId, isCurrent).then((candidate) => {
                if (!isCurrent() || !shouldRequestSuggestion(turnPhase(), isComposerEmpty())) return;
                closeCliPromptSuggestion(blockId);
                requestSuggestion(myTurnId, candidate);
            });
        });
    }, { defer: true }));

    function requestSuggestion(myTurnId: number, candidate: string | null): void {
        RpcApi.NextPromptSuggestionCommand(
            TabRpcClient,
            {
                block_id: blockId,
                generation: Date.now(),
                // The turn's shape (did it end on a question) is read from the whole conversation; what the
                // suggestion is built from is only what the person typed (`requests`).
                activity: opts.document && recentActivityEntries(opts.document()),
                requests: opts.document && personRequests(opts.document()),
                previous: takeUnreportedEnding(blockId),
                ...(candidate ? { candidate } : {}),
            },
            { timeout: AMBIENT_PULL_TIMEOUT_MS },
        ).then((result) => {
            if (activeTurnId !== myTurnId) return; // superseded by a newer turn
            // Checked again: the turn's outcome may have settled while the call ran.
            if (turnWasCutShort(turnPhase())) return;
            if (result.suggestion && isComposerEmpty()) {
                writeSuggestionMeta(blockId, result.suggestion);
                return;
            }
            // An empty answer (SKIP, or a check that withheld it) means the
            // suggestion already on screen is not the next thing to send. A turn
            // that never passed through Submitting would otherwise leave it up.
            if (!result.suggestion) clearSuggestion(blockId);
        }).catch(() => {
            // Silently ignore — no ghost text shows.
        });
    }
}
