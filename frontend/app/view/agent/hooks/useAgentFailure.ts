// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * useAgentFailure — owns the agent-pane failure-recovery surface.
 *
 * Subscribes to the per-block `agentfailure` wave event (the classified
 * `AgentFailure` from a non-zero exit) and forwards it into the pane
 * reducer as `FailureObserved` — which is what makes an authoritative
 * backend failure classification unconditionally end a working turn,
 * closing the "stuck Waiting after a rate-limit interruption" bug (see
 * ANALYSIS_AGENT_INPUT_LIFECYCLE_RATELIMIT_SENDNOW_2026_07_06).
 * The *active failure itself* (`state.failure`) now lives in
 * `AgentPaneState` — this hook reads it back via the `failure` accessor
 * passed in, instead of holding its own local copy that nothing else could
 * agree with. See docs/specs/SPEC_AGENT_PANE_UNIFIED_FAILURE_REDUCER_2026_07_06.md.
 *
 * What stays hook-local: the expanded-body toggle, the `retrying` flag, and
 * the auto-retry countdown/budget. None of these are facts anything
 * else in the app needs to agree on — they're pure view-presentation timing,
 * the same class as a `<Show>` toggle — so there's no drift risk in keeping
 * them here (same rationale the spec used to leave `expanded` local).
 *
 * The actual recovery *effects* (re-run the turn, re-auth, open Connectors) are
 * passed in by the caller so this hook stays presentation-only otherwise.
 *
 * Auto-retry: for transient classes (rate-limit / overload / network) a
 * countdown arms; clicking Retry fires immediately, reaching 0 fires
 * automatically, Dismiss cancels. Bounded by `AUTO_RETRY_BACKOFF_S` —
 * 5 rungs (5 s → 15 s → 30 s → 60 s → 120 s, each ±20% jittered), ~3.9 min
 * of coverage, then manual-only. See that constant for why the ladder is
 * this long and why it is nonetheless finite. The countdown runs whether or
 * not the pane is visible, like the question timeout, so a transient failure in
 * a background pane recovers on its own. It counts down to a fixed `retryAt`
 * rather than decrementing per tick, so a throttled background window fires on
 * time when its timer finally runs instead of falling behind. A network
 * failure whose API srv tracks arms no countdown while the retry on
 * reconnect is on: it waits for the API to answer. Its Retry goes through
 * the pane's failed-turn recovery either way (`reconnect`,
 * offline/failed-turn.ts).
 *
 * Spec: docs/specs/SPEC_AGENT_FAILURE_RECOVERY_UI_2026_06_16.md §4–§6,
 * REPORT_TIMERS_DEADLINES_AND_CLOCKS_AUDIT_2026_10_17 §4.2,
 * docs/specs/SPEC_OFFLINE_RESILIENCE_2026_10_20.md §4.3.
 */

import { createEffect, createMemo, createSignal, on, onCleanup, onMount, untrack, type Accessor, type Setter } from "solid-js";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import * as MOS from "@/app/store/mos";
import { getBlockMetaKeyAtom } from "@/app/store/global";
import { setBlockMeta } from "@/app/store/block-meta";
import { addEventListener as addPaneEventListener, type AgentPaneEvent } from "@/app/store/agent-pane-state-store";
import type { AgentPaneModel } from "@/app/store/agent-pane-model";
import type { PaneFailure } from "@/app/store/agent-pane-state/types";
import type { FailedTurnRecovery } from "../offline/failed-turn";
import { failureToRow, isTransient, type FailureActions, type FailureRow, type FailureViewState } from "../failure/failure-accessory";
import { formatResetTime } from "@/app/store/agent-unavailable";
import { agoLabel, failureVerdict, inLabel, isAccountCause, type AccountState, type FailureVerdict, type JudgedFailure } from "../failure/failure-verdict";
import { forgetRefusedSend, refusedSendOf } from "../failure/refused-send";
import { restoreRefusedSend } from "../failure/refused-send-restore";
import { isRefusedMessage } from "../failure/refused-message";
import { IN_FLIGHT_BLOCKER, registerRecycleBlocker } from "@/app/store/recycle-blockers";
import { copyErrorReport } from "@/app/errors/CopyErrorButton";
import { formatErrorReport } from "@/app/errors/error-report";
import { sourceOf } from "@/app/store/agent-pane-state/failure-precedence";
import type { FailureClearReason } from "@/app/store/agent-pane-state/types";
import { clearFailure, raiseFailure } from "../failure/failure-writer";
import { watchNoAnswerRow } from "../failure/no-answer-row";
import { watchUnusableRouteRow } from "../failure/unusable-route-row";
import type { AgentFailure } from "@/types/rpc/AgentFailure";
import { t } from "@/app/i18n/i18n";
import { openSettingsAt } from "@/app/view/settings/open-settings";

/** How long an armed Take over waits for its confirming click. */
export const TAKEOVER_CONFIRM_MS = 5000;

/**
 * Auto-retry ladder for transient provider failures (429 rate-limited, 529
 * overloaded, network). Exponential, bounded, then manual-only.
 *
 * Was `[5, 10]` — two attempts, ~15s of coverage. That is shorter than a
 * typical Anthropic 429/529 episode, so a genuinely transient overload
 * routinely exhausted the budget and dropped to manual-only while still
 * being retryable. This ladder covers ~4 minutes across 5 attempts, which
 * spans the common case without becoming an unbounded retry loop (the cap
 * is what stops a persistently-throttled turn from retrying forever — see
 * `endEpisode`).
 *
 * Deliberately NOT infinite: a turn that is still failing after ~4 minutes
 * is more likely a sustained outage or an account-level limit than a blip,
 * and at that point a human should decide. `SPEC_AGENT_FAILURE_RECOVERY_UI_2026_06_16.md` §6.
 */
const AUTO_RETRY_BACKOFF_S = [5, 15, 30, 60, 120] as const; // then manual-only

/** Jitter fraction applied to each ladder rung (±20%). */
const AUTO_RETRY_JITTER = 0.2;

/**
 * Spread concurrent retries so a fleet doesn't re-hit the API in lockstep.
 *
 * A Fleet broadcast, a cron sweep, or several loops can put many agents into
 * the same failure at the same instant; without jitter every one of them
 * retries on the identical second and can re-trigger the very 529 they are
 * backing off from. Applies ±`AUTO_RETRY_JITTER` and floors at 1s so the
 * visible countdown never starts at 0.
 *
 * Pure, with an injectable source, so the ladder is testable deterministically.
 */
export function jitteredBackoffSeconds(baseSeconds: number, rand: () => number = Math.random): number {
    const factor = 1 + (rand() * 2 - 1) * AUTO_RETRY_JITTER;
    return Math.max(1, Math.round(baseSeconds * factor));
}

/** How long a persisted account failure waits for srv's state of the agent before it is shown. */
export const SEED_WAIT_MS = 1500;
/** How long the "Open in another pane" notice may be off while srv still has it stored before it is put up again. */
export const ELSEWHERE_BACK_MS = 1000;

/**
 * A provider whose translator does not mark a failed `session_end` can still make the pane say `turn-ended completed`
 * a moment before or after the failure event. That is no success, so a completion counts only once this long has
 * passed with no failure beside it. Counting it restarted the retry ladder on every attempt: it reset the budget and
 * healed the row, so a throttled turn was retried every few seconds for as long as it failed.
 */
export const COMPLETION_GRACE_MS = 4000;
/** A failure this close before a `turn-ended` is that turn's own. */
const FAILURE_BEFORE_END_MS = 2000;

/** A usage limit's automatic resend comes this long after the reset, like srv's wake (`limit_wake.rs`), plus jitter. */
export const RESEND_AFTER_RESET_MS = 60_000;
export const RESEND_JITTER_MS = 120_000;
/** How often a row that counts minutes is redrawn: a quota line's "in N min", a lapsed note's "N min ago". */
const MINUTES_TICK_MS = 60_000;

export interface UseAgentFailureOptions {
    blockId: string;
    /** Per-pane dispatch handle — default-safe against post-unmount races. */
    model: AgentPaneModel;
    /** Reactive read of the canonical `state.failure` (single source of
     *  truth, set by `FailureObserved` / cleared by `FailureCleared` or the
     *  next `TurnStart`). */
    failure: Accessor<PaneFailure | null>;
    /**
     * What srv says about this agent's account (`accountStateOf` of its `agentruntime` state): the live
     * fact an `auth` or `usage_limit` row is judged against. Omitted is `unknown`: the row stays until
     * a turn completes or it is dismissed, as before.
     */
    liveAccount?: Accessor<AccountState>;
    /** Re-run the failed turn (re-send the last user message). */
    onRetry: () => void;
    /**
     * Re-authenticate this agent's provider account (P2).
     *
     * `turnAttempted` is forwarded from the failure the row was built from
     * (see {@link PaneFailure.turnAttempted}) and MUST be passed through to
     * `relogin({ retryAfterLogin })`: for a never-started agent (`false`)
     * there is no failed turn to re-run, and re-running anyway makes a
     * successful login silently re-send that agent's last OLD message.
     */
    onLoginAgain: (turnAttempted: boolean, event?: MouseEvent) => void;
    /**
     * Open a real terminal window for browser-based OAuth (Claude v2.1.x).
     *
     * Takes `turnAttempted` for the SAME reason {@link onLoginAgain} does, and
     * it must be forwarded the same way: this action recovers the pre-launch
     * row too, and a terminal login that "retries" a turn which never ran
     * resends the agent's last old message. Deriving it after the login
     * succeeds does not work — see loginViaTerminal's own doc comment.
     */
    onLoginViaTerminal: (turnAttempted: boolean) => void;
    /** Open Connectors → Accounts. */
    onOpenAccounts: () => void;
    /** Start a fresh agent session (context-window overflow recovery). */
    onNewSession: () => void;
    /**
     * Already-authenticated accounts for this agent's provider that could be
     * bound in one click — see `computeAccountBindCandidates`
     * (bind-account-candidates.ts). Reactive: the row re-derives its
     * "Use <name>" / "Use account…" vs. "Connectors → Accounts" action every
     * time this changes. Optional so callers that haven't wired the account
     * cache yet (e.g. tests) fall back to the pre-existing Connectors-only
     * behavior. See docs/specs/SPEC_AGENT_LOGIN_FLOW_TIGHTENING_2026_09_04.md §3.
     */
    bindCandidates?: Accessor<{ id: string; name: string }[]>;
    /** Bind one of `bindCandidates` (or open a picker for 2+) to this agent. */
    onBindAccount?: (e?: MouseEvent) => void;
    /**
     * Take this agent over from the other AgentMux instance running it
     * (`live_elsewhere`). Resolves once the agent is free here (the caller
     * then re-runs the turn when one was attempted); rejects with a
     * user-facing reason, which the row then shows. Only called after the
     * row's confirming second click. Optional — without it the row offers
     * no Take over. Spec: SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24.md §4.6.
     */
    onTakeOver?: (turnAttempted: boolean) => Promise<void>;
    /** Whether the pane shows a turn running. */
    working?: () => boolean;
    /** `open_in_other_pane`: focus the pane that holds the agent. */
    onGoThere?: (holderBlockId: string) => void;
    /** `open_in_other_pane`: stop the holder pane and run the agent here, sending the refused message. */
    onMoveHere?: () => Promise<void>;
    /**
     * `open_in_other_pane`: true once when the person already chose Move here, by opening the agent here
     * from the picker. The row then runs it as soon as the refusal arrives, with no second click.
     */
    moveHereAtOnce?: () => boolean;
    /** The pane's failed-turn recovery (offline/failed-turn.ts): a failure
     *  it waits on gets no timed retry, its Retry goes there, and the row's
     *  meta says what happens once the API is back. */
    reconnect?: Pick<FailedTurnRecovery, "waitsForReconnect" | "reconnectHint" | "retry" | "retryBusy" | "failureDismissed">;
}

export interface UseAgentFailureResult {
    /** The PaneRow descriptor for the current failure, or null when clear. */
    row: Accessor<FailureRow | null>;
    /** The current failure judged against what is true now, or null when there is none. A row is never
     *  hidden while this is `active`. */
    verdict: Accessor<FailureVerdict | null>;
}

/** The time a stored failure was recorded (`atMs`, written by srv), else `fallback`. */
function recordedAt(f: unknown, fallback: number): number {
    const at = (f as { atMs?: unknown } | null)?.atMs;
    return typeof at === "number" && Number.isFinite(at) && at > 0 ? at : fallback;
}

/** What srv adds to the `agentfailure` event: when it was recorded, and that this copy comes from the events srv keeps
 *  (sent to a window that subscribes anew: after a reload or a reconnect, or for a pane moved there). */
type FailureEvent = AgentFailure & { atMs?: number; replayed?: boolean };

/** Everything the hook's handlers share: view-local signals and the bookkeeping behind the countdown and the seed. */
interface FailureHookState {
    opts: UseAgentFailureOptions;
    expanded: Accessor<boolean>;
    setExpanded: Setter<boolean>;
    retrying: Accessor<boolean>;
    setRetrying: Setter<boolean>;
    autoRetryIn: Accessor<number | null>;
    setAutoRetryIn: Setter<number | null>;
    // Take over's two-step confirmation (`live_elsewhere` only). View-local,
    // like `expanded`: nothing else needs to agree on it.
    takeoverArmed: Accessor<boolean>;
    setTakeoverArmed: Setter<boolean>;
    takingOver: Accessor<boolean>;
    setTakingOver: Setter<boolean>;
    // Copy error (SPEC_ERROR_COPY_EVERYWHERE_2026_09_24.md surfaces 1/2) —
    // view-local feedback, same class as `expanded`/`retrying`: presentation
    // timing nothing else needs to agree on.
    copyState: Accessor<"idle" | "copied" | "failed">;
    setCopyState: Setter<"idle" | "copied" | "failed">;
    // What the failure is judged against, besides srv's account state (`opts.liveAccount`): the pane's last
    // completed turn, whether the auto-retry ladder is spent (a persisted failure read at mount has had no
    // ladder in this pane, so it starts spent), and a tick for a usage limit's reset passing.
    completedTurnAt: Accessor<number | null>;
    setCompletedTurnAt: Setter<number | null>;
    ladderEnded: Accessor<boolean>;
    setLadderEnded: Setter<boolean>;
    clockTick: Accessor<number>;
    setClockTick: Setter<number>;
    accountChangedAt: Accessor<number>;
    setAccountChangedAt: Setter<number>;
    disarmTimer: ReturnType<typeof setTimeout> | undefined;
    copyResetTimer: ReturnType<typeof setTimeout> | undefined;
    countdown: ReturnType<typeof setInterval> | undefined;
    autoRetries: number;
    // Set synchronously by `doRetry` right before it clears the row, and
    // consumed (reset to false) by the `state.failure` transition-effect
    // below. Distinguishes "this hook itself cleared the failure via Retry"
    // (same episode — keep the budget counting toward the cap) from "the
    // failure cleared because the user composed and sent a genuinely fresh
    // message, bypassing Retry" (a new episode — reset the budget). See the
    // effect's comment for why this replaces the previous ControllerStatus-
    // based check (reagent P1 on #1987).
    selfInitiatedClear: boolean;
    // True while the failure showing was read back from block meta at mount.
    failureFromMeta: boolean;
    // When the hook began, and when srv recorded the last failure event it took: what a replayed event is judged by.
    mountedAt: number;
    heardAt: number;
    // A `turn-ended completed` waiting out COMPLETION_GRACE_MS, and when the last live failure arrived.
    completionTimer: ReturnType<typeof setTimeout> | undefined;
    lastFailureAt: number;
    // The usage limit's one automatic resend: its timer, and the reset it was last made for (one per reset).
    resendTimer: ReturnType<typeof setTimeout> | undefined;
    /** The reset the pending resend waits for: a later reset replaces it. */
    resendFor: number | undefined;
    resentReset: number | undefined;
    /** The failure srv has stored for this pane now. */
    stored: Accessor<unknown>;
    /** This pane started the turn that is running, so what it sent may still be taken. */
    ownTurn: Accessor<boolean>;
    setOwnTurn: Setter<boolean>;
    /** When srv recorded the "Open in another pane" notice that the person dismissed or acted on. */
    noticeDoneWith: number | undefined;
}

function createFailureHookState(opts: UseAgentFailureOptions): FailureHookState {
    const [expanded, setExpanded] = createSignal(false);
    const [retrying, setRetrying] = createSignal(false);
    const [autoRetryIn, setAutoRetryIn] = createSignal<number | null>(null);
    const [takeoverArmed, setTakeoverArmed] = createSignal(false);
    const [takingOver, setTakingOver] = createSignal(false);
    const [copyState, setCopyState] = createSignal<"idle" | "copied" | "failed">("idle");
    const [completedTurnAt, setCompletedTurnAt] = createSignal<number | null>(null);
    const [ladderEnded, setLadderEnded] = createSignal(false);
    const [clockTick, setClockTick] = createSignal(0);
    const [accountChangedAt, setAccountChangedAt] = createSignal(0);
    const [ownTurn, setOwnTurn] = createSignal(false);
    return {
        opts,
        expanded, setExpanded,
        retrying, setRetrying,
        autoRetryIn, setAutoRetryIn,
        takeoverArmed, setTakeoverArmed,
        takingOver, setTakingOver,
        copyState, setCopyState,
        completedTurnAt, setCompletedTurnAt,
        ladderEnded, setLadderEnded,
        clockTick, setClockTick,
        accountChangedAt, setAccountChangedAt,
        disarmTimer: undefined,
        copyResetTimer: undefined,
        countdown: undefined,
        autoRetries: 0,
        selfInitiatedClear: false,
        failureFromMeta: false,
        mountedAt: Date.now(),
        heardAt: 0,
        completionTimer: undefined,
        lastFailureAt: 0,
        resendTimer: undefined,
        resendFor: undefined,
        resentReset: undefined,
        stored: getBlockMetaKeyAtom(opts.blockId, "agent:last_failure"),
        ownTurn, setOwnTurn,
        noticeDoneWith: undefined,
    };
}

function cancelResend(s: FailureHookState) {
    clearTimeout(s.resendTimer);
    s.resendTimer = undefined;
    s.resendFor = undefined;
}

function cancelCountdown(s: FailureHookState) {
    if (s.countdown) clearInterval(s.countdown);
    s.countdown = undefined;
    s.setAutoRetryIn(null);
}

function disarmTakeover(s: FailureHookState) {
    if (s.disarmTimer) clearTimeout(s.disarmTimer);
    s.disarmTimer = undefined;
    s.setTakeoverArmed(false);
}

// ReAgent P2 on #3838: copyState is "same class as expanded/retrying" per
// its own doc comment, so it must reset everywhere those do — otherwise
// a Copy click on failure A can leave a stale "Copied"/"Copy failed"
// label on failure B if B arrives within the 2s window.
function resetCopyState(s: FailureHookState) {
    clearTimeout(s.copyResetTimer);
    s.copyResetTimer = undefined;
    s.setCopyState("idle");
}

function clear(s: FailureHookState, reason: FailureClearReason = "dismissed") {
    cancelCountdown(s);
    disarmTakeover(s);
    clearFailure(s.opts.model, { reason });
    s.setExpanded(false);
    s.setRetrying(false);
    resetCopyState(s);
}

// End the failure *episode*: clear the row AND restore the auto-retry
// budget. Used when the user explicitly dismisses or a genuinely new turn
// resolves the failure — NOT by `doRetry` (an auto-retry is still part of
// the same episode and must keep counting toward the cap, else a
// persistently-throttled turn would auto-retry forever). Spec §6.
function endEpisode(s: FailureHookState) {
    s.autoRetries = 0;
    clear(s, "episode-ended");
}

function doRetry(s: FailureHookState) {
    // This turn's retry is already on its way: nothing more to send.
    if (s.opts.reconnect?.retryBusy()) return;
    cancelCountdown(s);
    s.setRetrying(true);
    s.selfInitiatedClear = true;
    // A failed turn the recovery tracks is retried there: once, with its attachments.
    if (!s.opts.reconnect?.retry()) s.opts.onRetry();
    // The next turn's lifecycle clears the row (a new turn = no failure);
    // also clear locally so the banner goes away immediately. Keep
    // `autoRetries` — an auto-fired retry stays within the episode's cap
    // (the transition-effect below sees `selfInitiatedClear` and skips
    // the reset it would otherwise apply).
    clear(s, "retried");
}

function armAutoRetry(s: FailureHookState) {
    if (s.autoRetries >= AUTO_RETRY_BACKOFF_S.length) return; // capped → manual only
    const seconds = jitteredBackoffSeconds(AUTO_RETRY_BACKOFF_S[s.autoRetries]);
    s.autoRetries += 1;
    const retryAt = Date.now() + seconds * 1000;
    s.setAutoRetryIn(seconds);
    s.countdown = setInterval(() => {
        const left = Math.ceil((retryAt - Date.now()) / 1000);
        if (left <= 0) {
            doRetry(s);
        } else {
            s.setAutoRetryIn(left);
        }
    }, 1000);
}

/** What the mount-time seed hands the live handlers: end its wait, and drop its timer. */
interface SeedHandle {
    settle: () => void;
    stop: () => void;
}

// P1.2 — Seed from persisted block meta so the recovery banner survives
// tab switches and page reloads. Read once on mount; the MPS event
// subscription handles live updates for the current session.
// (SPEC_AGENT_ERROR_FRAMEWORK_2026_06_20 §4 P1.2)
function seedStoredFailure(s: FailureHookState, verdictOf: (pf: JudgedFailure) => FailureVerdict): SeedHandle {
    const { opts } = s;
    const mountedAt = Date.now();
    const persistedAtom = getBlockMetaKeyAtom(opts.blockId, "agent:last_failure");
    const pf = persistedAtom();
    // Seed the reducer's canonical `state.failure` (not a local signal —
    // see the module doc comment). The pane is freshly mounted here, so
    // there's no working turn to force-end; FailureObserved's `turnWasEnded`
    // check is false and it just records the failure.
    //
    // Judged before it is shown (spec §3.4): a failure whose cause is over by now is not
    // raised at all. An account failure waits briefly for srv's state of the agent, so a healed
    // one never flashes; a transient one has had no ladder in this pane, so it comes back as a
    // lapsed note, not as a live retry.
    let seedTimer: ReturnType<typeof setTimeout> | undefined;
    // Set once the persisted failure has been judged, or overtaken by a live failure or a new turn.
    let seeded = false;
    const settle = () => {
        seeded = true;
        clearTimeout(seedTimer);
    };
    if (pf) {
        const at = recordedAt(pf, Date.now());
        s.failureFromMeta = true;
        const seed = () => {
            // A live failure or a turn that began while it waited is newer than the stored one.
            if (opts.failure()) return;
            if (verdictOf({ data: pf, at }) === "healed") return;
            raiseFailure(opts.model, { source: "seed", failure: pf, at, since: mountedAt });
        };
        if (isTransient(pf.code)) s.setLadderEnded(true);
        if (isAccountCause(pf.code) && opts.liveAccount && opts.liveAccount() === "unknown") {
            // Until srv says, or for SEED_WAIT_MS, whichever comes first.
            const once = () => {
                if (seeded) return;
                seeded = true;
                seed();
            };
            seedTimer = setTimeout(once, SEED_WAIT_MS);
            createEffect(() => {
                if (opts.liveAccount!() !== "unknown") once();
            });
        } else {
            seed();
        }
    }
    return { settle, stop: () => clearTimeout(seedTimer) };
}

/** Whether a replayed failure says nothing new: it is from before this pane (the stored one's business,
 *  `seedStoredFailure`), the pane has had it already, or its cause is over. */
function replayToIgnore(s: FailureHookState, f: FailureEvent, recorded: number): boolean {
    if (recorded < s.mountedAt || recorded <= s.heardAt) return true;
    const live = { account: s.opts.liveAccount?.() ?? "unknown", completedTurnAt: s.completedTurnAt(), ladderEnded: true };
    return failureVerdict({ data: f, at: recorded }, live, Date.now()) === "healed";
}

function onLiveFailure(s: FailureHookState, f: FailureEvent, settleSeed: () => void) {
    const { opts } = s;
    // A replayed failure that is left was missed while the pane was up: it is shown, and never retried by itself.
    const replayed = f.replayed === true;
    const recorded = recordedAt(f, 0);
    if (replayed && replayToIgnore(s, f, recorded)) return;
    s.heardAt = recorded;
    settleSeed();
    cancelCountdown(s);
    // A new failure never inherits an armed Take over: its row must
    // start at the first click again (ReAgent P1 on #3742).
    disarmTakeover(s);
    s.setExpanded(false);
    s.setRetrying(false);
    resetCopyState(s);
    // Reducer-side: records state.failure AND unconditionally ends
    // a still-working turn — see FailureObserved's reducer case.
    // Like a stored one, a replayed failure is older than the pane's view of the account: the state is current.
    s.failureFromMeta = replayed;
    s.lastFailureAt = Date.now();
    raiseFailure(opts.model, { source: "live", failure: f, at: replayed ? recorded : Date.now() });
    // A failure that finds the ladder spent is the end of it: the row becomes the lapsed note. A replayed one gets
    // no ladder.
    s.setLadderEnded(isTransient(f.code) && (replayed || s.autoRetries >= AUTO_RETRY_BACKOFF_S.length));
    if (!replayed && isTransient(f.code) && !opts.reconnect?.waitsForReconnect(f.code)) armAutoRetry(s);
}

// Restore the full auto-retry budget once the LAST turn genuinely
// succeeded — a later unrelated transient failure must get its own full
// ladder, not inherit a stale count from turns ago. `turn-ended`
// with outcome "completed" is the reducer's own authoritative verdict
// (emitted only by the real `TurnEnd` command, driven by the CLI's own
// session_end/result frame on stdout) — a strictly more reliable
// signal than the previous approach of inferring success from
// `ControllerStatus: done` NOT being followed by an `agentfailure`,
// which depended on the underlying OS process actually exiting between
// turns. Persistent-mode agents never do (the exact case this PR's
// FailureObserved fix targets), so that inference could never fire for
// them (#1987). A failed turn ends with outcome "errored"
// (via FailureObserved or a failed TurnEnd), never "completed", so this
// can never misfire on a failure.
function onPaneEvent(s: FailureHookState, settleSeed: () => void, blockId: string, event: AgentPaneEvent) {
    if (blockId !== s.opts.blockId) return;
    if (event.type === "turn-started") {
        settleSeed();
        s.setOwnTurn(true);
        // A turn begun here (the person's own send) takes the place of a resend waiting for a reset.
        cancelResend(s);
    }
    if (event.type === "turn-ended" && event.outcome === "completed") {
        // A turn that failed ends too (see COMPLETION_GRACE_MS): it counts as done only if no failure comes beside it.
        const endedAt = Date.now();
        clearTimeout(s.completionTimer);
        s.completionTimer = setTimeout(() => {
            s.completionTimer = undefined;
            if (s.lastFailureAt >= endedAt - FAILURE_BEFORE_END_MS) return;
            s.autoRetries = 0;
            s.setCompletedTurnAt(Date.now());
        }, COMPLETION_GRACE_MS);
    }
}

function copyError(s: FailureHookState) {
    const { opts } = s;
    const pf = opts.failure();
    if (!pf) return;
    const f = pf.data;
    const metaParts: string[] = [f.code];
    if (f.signal != null) metaParts.push(`signal ${f.signal}`);
    else if (f.exitCode != null) metaParts.push(`exit ${f.exitCode}`);
    if (f.retryable) metaParts.push("retryable");
    const detailParts: string[] = [];
    if (f.detail) detailParts.push(f.detail);
    if (f.stderrTail) detailParts.push(f.stderrTail);
    const report = formatErrorReport({
        title: f.title || t("failureRow.runFailed"),
        message: metaParts.join(" · "),
        where: `Agent failure · pane ${opts.blockId.slice(0, 8)}`,
        details: detailParts.length > 0 ? detailParts.join("\n\n") : undefined,
    });
    clearTimeout(s.copyResetTimer);
    void copyErrorReport(report).then((ok) => {
        s.setCopyState(ok ? "copied" : "failed");
        s.copyResetTimer = setTimeout(() => s.setCopyState("idle"), 2000);
    });
}

// Reset the budget when `state.failure` clears WITHOUT this hook having
// initiated the clear itself — i.e. the user composed and sent a
// genuinely fresh message while the failure row was still showing,
// bypassing Retry entirely. `TurnStart` (reducer-turn.ts) unconditionally
// clears `state.failure` the instant that happens, which this effect
// observes directly. An auto-fired or manually-clicked Retry ALSO clears
// `state.failure` (via `clear()`), but must NOT reset the budget — same
// episode, still bound by the same ladder cap (`armAutoRetry`) — so `doRetry` sets
// `selfInitiatedClear` first; this effect consumes (and resets) that
// flag on every transition it observes.
//
// This replaces a previous ControllerStatus-based check for the same
// fresh-message case that fired on the backend's async `running` event —
// but `TurnStart` clears `state.failure` synchronously, well before that
// async event round-trips, so the old check never actually saw a
// non-null failure by the time it ran (reagent P1 on #1987: the check
// was dead code in practice). Watching the signal transition directly,
// instead of re-deriving it from a separate, slower async event, is the
// correct fix — and it works for persistent-mode agents too, unlike the
// mechanism it replaces.
function watchFailureCleared(s: FailureHookState) {
    let hadFailure = s.opts.failure() != null;
    createEffect(() => {
        const hasFailureNow = s.opts.failure() != null;
        if (hadFailure && !hasFailureNow && !s.selfInitiatedClear) {
            s.autoRetries = 0;
        }
        // Whatever cleared the row, an armed Take over and a running countdown belong to it: left
        // alone, the countdown would send the person's newest message a second time.
        if (!hasFailureNow) {
            disarmTakeover(s);
            cancelCountdown(s);
        }
        hadFailure = hasFailureNow;
        s.selfInitiatedClear = false;
    });
}

// First click arms, the second (within TAKEOVER_CONFIRM_MS) runs `run`: both Take over and Move here stop
// the agent where it is running, so neither fires on one click.
function confirmed(s: FailureHookState, run: () => Promise<void>, failedTitle: () => string, alreadyChosen = false) {
    const { opts } = s;
    if (s.takingOver()) return;
    if (!alreadyChosen && !s.takeoverArmed()) {
        s.setTakeoverArmed(true);
        s.disarmTimer = setTimeout(() => disarmTakeover(s), TAKEOVER_CONFIRM_MS);
        return;
    }
    disarmTakeover(s);
    s.setTakingOver(true);
    // A resend inside `run` starts a turn, which clears the failure; keep it to bring the row back.
    const before = opts.failure();
    run().then(
        () => {
            s.setTakingOver(false);
            endEpisode(s);
        },
        (err: unknown) => {
            s.setTakingOver(false);
            const pf = opts.failure() ?? before;
            if (!pf) return;
            // Keep the row, but say why it failed: written as the row's own source, so it replaces it.
            raiseFailure(opts.model, {
                source: sourceOf(pf),
                failure: {
                    ...pf.data,
                    get title() { return failedTitle(); },
                    detail: err instanceof Error ? err.message : String(err),
                },
                at: Date.now(),
            });
        },
    );
}

function takeOver(s: FailureHookState, turnAttempted: boolean) {
    const onTakeOver = s.opts.onTakeOver;
    if (onTakeOver) confirmed(s, () => onTakeOver(turnAttempted), () => t("agentFailure.takeOverFailed"));
}

function moveHere(s: FailureHookState, alreadyChosen = false) {
    const onMoveHere = s.opts.onMoveHere;
    const move = async () => {
        await onMoveHere!();
        noticeIsDoneWith(s);
    };
    if (onMoveHere) confirmed(s, move, () => t("agentFailure.moveHereFailed"), alreadyChosen);
}

// The agent was opened here from the picker: that was the choice Move here asks a second click for.
function watchMoveHereAtOnce(s: FailureHookState) {
    createEffect(() => {
        const pf = s.opts.failure();
        if (pf?.data.code !== "open_in_other_pane") return;
        if (s.opts.moveHereAtOnce?.()) moveHere(s, true);
    });
}

/** What srv has stored for a pane whose agent is open in another one. */
function storedElsewhere(s: FailureHookState): AgentFailure | undefined {
    const stored = s.stored() as AgentFailure | null | undefined;
    return stored?.code === "open_in_other_pane" ? stored : undefined;
}

function noticeIsDoneWith(s: FailureHookState) {
    const stored = untrack(() => storedElsewhere(s));
    if (stored) s.noticeDoneWith = recordedAt(stored, 0);
}

// srv has the refusal stored for as long as the agent is open in the other pane, and the notice follows it.
//
// It takes the refusal back when the pane that had the agent is gone: there is nothing to go to or to move, and the
// next message starts the agent here. A move under way ends the row itself, and sends the message this pane refused.
//
// While it is stored, a notice that is off comes back: the stored state may arrive after the pane was mounted, and a
// turn this pane starts by itself takes the row off. Not when the person was done with it, and not while a turn of this
// pane runs, which srv may have taken.
function watchElsewhere(s: FailureHookState) {
    const { opts } = s;
    const working = () => opts.working?.() ?? false;
    createEffect(
        on(
            () => storedElsewhere(s) !== undefined,
            (elsewhere, was) => {
                const shown = opts.failure()?.data;
                if (was && !elsewhere && !s.takingOver() && shown?.code === "open_in_other_pane") dismissRow(s, shown);
            },
        ),
    );
    createEffect(() => {
        if (!working()) s.setOwnTurn(false);
    });
    createEffect(() => {
        const stored = storedElsewhere(s);
        if (!stored || opts.failure() || s.takingOver() || (s.ownTurn() && working())) return;
        const at = recordedAt(stored, 0);
        const timer = setTimeout(() => {
            if (at === s.noticeDoneWith) return;
            raiseFailure(opts.model, { source: "live", failure: stored, at: at || Date.now(), endsTurn: false });
        }, ELSEWHERE_BACK_MS);
        onCleanup(() => clearTimeout(timer));
    });
}

// The failure against what is true now (failure-verdict.ts).
//
// srv's account state can lag a failure that just arrived (the agent still reads idle for a moment
// after an auth failure), so for a failure that arrived in this pane the state counts only once it
// has changed since. A failure read back at mount is older than the pane, and the state is current.
function watchAccount(s: FailureHookState) {
    const { opts } = s;
    let lastAccount = opts.liveAccount?.() ?? "unknown";
    createEffect(() => {
        const now = opts.liveAccount?.() ?? "unknown";
        if (now === lastAccount) return;
        lastAccount = now;
        s.setAccountChangedAt(Date.now());
    });
}

function verdictOf(s: FailureHookState, pf: JudgedFailure): FailureVerdict {
    s.clockTick();
    const stateIsCurrent = s.failureFromMeta || s.accountChangedAt() > pf.at;
    return failureVerdict(
        pf,
        {
            account: stateIsCurrent ? (s.opts.liveAccount?.() ?? "unknown") : "unknown",
            completedTurnAt: s.completedTurnAt(),
            ladderEnded: s.ladderEnded(),
        },
        Date.now(),
    );
}

// A usage limit ends when its reset passes, with no event to say so: look again then.
function watchUsageReset(s: FailureHookState) {
    createEffect(() => {
        const failure = s.opts.failure()?.data;
        const reset = failure?.resetsAtMs;
        if (reset == null) return;
        const wait = reset - Date.now();
        if (wait <= 0 || wait > 2 ** 31 - 1) return;
        const timer = setTimeout(() => s.setClockTick((n) => n + 1), wait + 1000);
        // A usage limit's row says how long is left, so it is redrawn as the minutes go.
        const tick = failure?.code === "usage_limit" ? setInterval(() => s.setClockTick((n) => n + 1), MINUTES_TICK_MS) : undefined;
        onCleanup(() => {
            clearTimeout(timer);
            clearInterval(tick);
        });
    });
}

// A lapsed note says how long ago it failed, and nothing else happens to it: redraw it as the minutes go.
function watchLapsedAge(s: FailureHookState, verdict: Accessor<FailureVerdict | null>) {
    createEffect(() => {
        if (verdict() !== "lapsed") return;
        const tick = setInterval(() => s.setClockTick((n) => n + 1), MINUTES_TICK_MS);
        onCleanup(() => clearInterval(tick));
    });
}

/** The usage limit's row in plain words, or undefined when the reset is not known or has passed. */
export function quotaLine(f: AgentFailure, now: number): string | undefined {
    if (f.code !== "usage_limit" || f.resetsAtMs == null || f.resetsAtMs <= now) return undefined;
    return t("agentFailure.outOfQuota", { time: formatResetTime(f.resetsAtMs, now), in: inLabel(f.resetsAtMs, now) });
}

// Nothing is sent while a usage limit holds. When its reset has passed, the message the limit stopped is sent once,
// by the pane that showed it: not again for the same reset, and not if the person sent something else meanwhile (a new
// turn, or a dismiss) or a turn has completed since (the account moved and it went through). It outlives the row,
// which heals at the reset itself. The delay is srv's wake's, with jitter, so panes on one account do not all go at once.
function watchUsageResend(s: FailureHookState) {
    createEffect(() => {
        const pf = s.opts.failure();
        const reset = pf?.data.code === "usage_limit" ? pf.data.resetsAtMs : undefined;
        if (!pf || reset == null || pf.turnAttempted === false || s.resentReset === reset) return;
        // The same reset keeps its timer; a replacement limit with a later reset moves the send to that reset.
        if (s.resendTimer && s.resendFor === reset) return;
        cancelResend(s);
        const wait = reset + RESEND_AFTER_RESET_MS + Math.random() * RESEND_JITTER_MS - Date.now();
        if (wait > 2 ** 31 - 1) return;
        s.resendFor = reset;
        s.resendTimer = setTimeout(() => {
            s.resendTimer = undefined;
            s.resendFor = undefined;
            const done = s.completedTurnAt();
            if (done != null && done > pf.at) return;
            s.resentReset = reset;
            s.opts.onRetry();
        }, Math.max(wait, 0));
    });
}

/** The refused message a row says was not sent: for an agent open in another pane, and for a sign-in failure. AgentMux's
 *  own document is not the person's words. */
function heldFor(blockId: string, code: PaneFailure["data"]["code"]): string | undefined {
    if (code !== "open_in_other_pane" && code !== "auth") return undefined;
    const kept = refusedSendOf(blockId);
    return kept?.system ? undefined : kept?.text;
}

/** The row's view flags: what is expanded, counting down, armed or copied, and what the recovery says. */
function rowViewState(s: FailureHookState, pf: PaneFailure, verdict: FailureVerdict | null): FailureViewState {
    const { opts } = s;
    // Read here, not only in the verdict: the verdict's value does not change as the minutes go, so a row that follows
    // only it never redraws, and a usage limit's "in 24 min" would stand still.
    s.clockTick();
    return {
        expanded: s.expanded(),
        autoRetryIn: s.autoRetryIn(),
        retrying: s.retrying() || (opts.reconnect?.retryBusy() ?? false),
        // Selects the auth arm's "Log in" vs "Login Again" label and
        // the row's accent — see failure-accessory's FailureViewState.
        turnAttempted: pf.turnAttempted,
        bindCandidates: opts.bindCandidates?.(),
        takeoverArmed: s.takeoverArmed(),
        takingOver: s.takingOver(),
        copyState: s.copyState(),
        reconnectHint: opts.reconnect?.reconnectHint() ?? null,
        notSent: heldFor(opts.blockId, pf.data.code),
        verdict: verdict ?? undefined,
        agoLabel: agoLabel(pf.at, Date.now()),
        quotaLine: quotaLine(pf.data, Date.now()),
        tries: s.autoRetries,
    };
}

function dismissRow(s: FailureHookState, f: PaneFailure["data"]) {
    const { opts } = s;
    // Dismissed is done with: don't read a network failure back
    // on the next mount, where it would be offered again.
    // Network only: srv reads the usage-limit and sign-in
    // classes to route work by account.
    if (f.code === "network") {
        setBlockMeta(opts.blockId, { "agent:last_failure": null }).catch(() => {});
    }
    // Before the row clears: a clear the recovery didn't hear
    // about first reads as the operator's send, not a dismiss.
    // Not for a message that was not sent: its row is not the turn the recovery tracks.
    if (!isRefusedMessage(f)) opts.reconnect?.failureDismissed();
    // Dismissed is the person's answer: the limit's resend is not made behind it.
    cancelResend(s);
    // A message this pane refused has nobody to send it once the row is gone (not signed in, a send that failed, the
    // agent open in another pane): it goes back to the composer. With none kept this does nothing.
    void restoreRefusedSend(opts.blockId);
    if (f.code === "open_in_other_pane") noticeIsDoneWith(s);
    endEpisode(s);
}

/** The recovery actions the row offers, each wired to the caller's effect or to this hook's own state. */
function rowActions(s: FailureHookState, pf: PaneFailure): FailureActions {
    const { opts } = s;
    const f = pf.data;
    return {
        retry: () => doRetry(s),
        copyError: () => copyError(s),
        // Forwarded the SAME `turnAttempted` the row was built from, so
        // the button's label and its relogin() argument can never
        // disagree about which case this is (a never-started agent must
        // not have an old message re-sent after a successful login).
        loginAgain: (event) => opts.onLoginAgain(pf.turnAttempted ?? true, event),
        // Same single-source forwarding as loginAgain above.
        loginViaTerminal: () => opts.onLoginViaTerminal(pf.turnAttempted ?? true),
        openAccounts: opts.onOpenAccounts,
        openSettings: () => void openSettingsAt("advanced"),
        bindAccount: opts.onBindAccount ?? (() => {}),
        newSession: opts.onNewSession,
        toggleDetails: () => s.setExpanded((v) => !v),
        dismiss: () => dismissRow(s, f),
        takeOver: opts.onTakeOver ? () => takeOver(s, pf.turnAttempted ?? true) : undefined,
        goThere: opts.onGoThere && f.holderBlockId ? () => opts.onGoThere!(f.holderBlockId!) : undefined,
        moveHere: opts.onMoveHere ? () => moveHere(s) : undefined,
    };
}

export function useAgentFailure(opts: UseAgentFailureOptions): UseAgentFailureResult {
    const s = createFailureHookState(opts);
    // A reload doesn't re-arm the countdown: neither the stored failure nor a replayed event does.
    onCleanup(registerRecycleBlocker(() => (s.autoRetryIn() != null ? "a failed turn is about to be retried" : null), IN_FLIGHT_BLOCKER));

    onMount(() => {
        const seed = seedStoredFailure(s, (pf) => verdictOf(s, pf));
        const unsubFailure = onMuxEvent(
            WpsEvent.AgentFailure,
            (f) => onLiveFailure(s, f, seed.settle),
            MOS.makeORef("block", opts.blockId),
        );
        const unsubTurnEnded = addPaneEventListener((blockId, event) => onPaneEvent(s, seed.settle, blockId, event));
        onCleanup(() => {
            seed.stop();
            unsubFailure();
            unsubTurnEnded();
            cancelCountdown(s);
            disarmTakeover(s);
            clearTimeout(s.copyResetTimer);
            clearTimeout(s.completionTimer);
            cancelResend(s);
        });
    });

    watchFailureCleared(s);
    watchNoAnswerRow(opts.blockId, opts.model, opts.failure);
    watchUnusableRouteRow(opts.blockId, opts.model, opts.failure);
    watchMoveHereAtOnce(s);
    watchElsewhere(s);
    watchAccount(s);
    watchUsageResend(s);
    const verdict = createMemo((): FailureVerdict | null => {
        const pf = opts.failure();
        return pf ? verdictOf(s, pf) : null;
    });
    watchUsageReset(s);

    // A healed failure leaves without a click (spec §3.2): the cause is over, and the transcript and the
    // Swarm already show the agent working again. Silent, as the operator decided.
    createEffect(() => {
        if (verdict() === "healed") endEpisode(s);
    });
    watchLapsedAge(s, verdict);

    const row = (): FailureRow | null => {
        const pf = opts.failure();
        if (!pf) return null;
        return failureToRow(pf.data, rowViewState(s, pf, verdict()), rowActions(s, pf));
    };

    return { row, verdict };
}
