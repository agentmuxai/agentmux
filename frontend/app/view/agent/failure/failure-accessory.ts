// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * failure-accessory — pure projection of an `AgentFailure` (the classified
 * cause of a non-zero agent exit, carried by the `agentfailure` wave event)
 * into the shared **PaneRow** accessory model. The per-error-class **recovery
 * actions** live here as one map; the row chrome is `<PaneRow>` — the same
 * primitive the session digest / ActivityDock / fork bar render through.
 *
 * "Derive from a source of truth" (no parallel store): the caller passes the
 * live failure + transient view flags + action handlers; this returns a
 * fully-resolved descriptor.
 *
 * Spec: docs/specs/SPEC_AGENT_FAILURE_RECOVERY_UI_2026_06_16.md §3–§4.
 */

import type { PaneRowAction } from "../components/PaneRow";
import type { AgentFailure } from "@/types/rpc/AgentFailure";
import type { FailureVerdict } from "./failure-verdict";
import { NO_ACCOUNT_LINKED_TITLE, NOT_SIGNED_IN_TITLE, ROUTE_CREDITS_TITLE } from "@/app/store/agent-unavailable";
import { t } from "@/app/i18n/i18n";
import { isRefusedMessage, type RefusedMessageFailure } from "./refused-message";

/** Handlers the pane wires to the recovery actions. */
export interface FailureActions {
    /** Re-run the failed turn (re-send the last user message → resumes via `--resume`). */
    retry: () => void;
    /** Re-authenticate this agent's provider account (auth failures). */
    loginAgain: (event?: MouseEvent) => void;
    /** Open a real terminal window so the browser OAuth can open, then poll for creds. */
    loginViaTerminal: () => void;
    /** Open Connectors → Accounts. */
    openAccounts: () => void;
    /** Open Settings › Advanced, where Google Cloud billing is confirmed. */
    openSettings: () => void;
    /**
     * Bind an already-authenticated account (of this agent's provider) to
     * this agent, replacing the round-trip through Connectors. Receives the
     * click event so the caller can anchor a picker popover at the click
     * position when there's more than one candidate — see
     * SPEC_AGENT_LOGIN_FLOW_TIGHTENING_2026_09_04.md §3.2. Never fires a
     * retry itself (§3.4) — binding only clears the way; the row's own
     * Retry/Login-Again action (or the auto-unblock in useAgentControllerStatus)
     * is what acts on it.
     */
    bindAccount: (e?: MouseEvent) => void;
    /** Start a fresh agent session — recovery for a context-window overflow,
     *  where resuming the same (full) session would only re-fail. */
    newSession: () => void;
    /** Toggle the expanded stderr-tail body. */
    toggleDetails: () => void;
    /** Copy this failure as an error report (title, meta, detail, stderr
     *  tail) — SPEC_ERROR_COPY_EVERYWHERE_2026_09_24.md surface 1/2. */
    copyError: () => void;
    /** Clear the failure (dismiss the row). */
    dismiss: () => void;
    /**
     * Take this agent over from the other AgentMux instance running it
     * (`live_elsewhere`). Two-step: the first click arms, the second — while
     * {@link FailureViewState.takeoverArmed} — confirms. The caller owns the
     * arming; this row only renders it.
     * Spec: SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24.md §4.6.
     */
    takeOver?: () => void;
    /** `open_in_other_pane`: focus the pane that holds this agent. */
    goThere?: () => void;
    /** `open_in_other_pane`: stop that pane and run the agent here. Two-step, like {@link takeOver}. */
    moveHere?: () => void;
}

/** Transient view state for the failure row (no backing store). */
export interface FailureViewState {
    /**
     * Whether a turn was ever attempted before this failure — mirrors
     * {@link PaneFailure.turnAttempted}. `false` only for the synthetic
     * pre-launch auth failure raised when the mount-time launch flow bails
     * with `auth_failed`, i.e. the case that used to render its own
     * separate blue "Log in" bar. Drives the auth arm's label and accent
     * below; the caller separately uses it to pick `relogin`'s
     * `retryAfterLogin`. Defaults to `true` (a real, turn-following
     * failure) when omitted.
     * See docs/specs/PLAN_LOGIN_CTA_SURFACE_CONSOLIDATION_2026_09_02.md.
     */
    turnAttempted?: boolean;
    /**
     * Already-authenticated accounts for this agent's provider that could be
     * bound in one click, excluding the account already linked here — see
     * `computeAccountBindCandidates` (bind-account-candidates.ts). Empty or
     * omitted → the auth row shows "Connectors → Accounts" as it did before Bind;
     * non-empty → it shows "Use <name>" (one candidate) or "Use account…"
     * (2+, opens a picker) instead. See
     * docs/specs/SPEC_AGENT_LOGIN_FLOW_TIGHTENING_2026_09_04.md §3.1.
     */
    bindCandidates?: { id: string; name: string }[];
    /** stderr tail revealed. */
    expanded: boolean;
    /** Seconds left on the auto-retry countdown, or null when not armed. */
    autoRetryIn: number | null;
    /** True while a retry is in flight (disables the button). */
    retrying: boolean;
    /** `live_elsewhere` and `open_in_other_pane`: the Take over / Move here button was clicked once and awaits the confirming click. */
    takeoverArmed?: boolean;
    /** `live_elsewhere`: the takeover request is in flight (disables the button). */
    takingOver?: boolean;
    /** Transient feedback for the Copy error action — mirrors
     *  `<CopyErrorButton>`'s own idle/copied/failed states, since a
     *  `PaneRowAction` has no feedback mechanism of its own. Defaults to
     *  "idle". */
    copyState?: "idle" | "copied" | "failed";
    /** A network failure that waits for its API to answer again: what
     *  happens then, or what became of its retry, added to the meta line. */
    reconnectHint?: string | null;
    /** `open_in_other_pane`: the message the pane refused, which Move here sends. */
    notSent?: string;
    /** The failure judged against what is true now (failure-verdict.ts). `lapsed` is a transient failure
     *  whose retries are spent: a muted note with Retry and Dismiss. Omitted is `active`. */
    verdict?: FailureVerdict;
    /** "12 min ago", for the lapsed note. */
    agoLabel?: string;
    /** A usage limit with a known reset, in plain words: "Out of quota until 3:10 AM, in 24 min". It is the
     *  row's one line, in place of the class title. */
    quotaLine?: string;
    /** Automatic retries made so far for this episode: with `autoRetryIn`, "tried 3 times, next in 60 s". */
    tries?: number;
}

/** Per-class sigil. */
const ICON: Record<AgentFailure["code"], string> = {
    auth: "🔐",
    route_refused: "🚧",
    account_refused: "🏢",
    rate_limited: "⏱",
    overloaded: "🌀",
    network: "🌐",
    usage_limit: "🚫",
    context_exceeded: "📏",
    max_turns: "🔁",
    killed: "⛔",
    spawn_failure: "🧩",
    no_output: "❔",
    unknown_non_zero: "⚠",
    agent_deleted: "🗑",
    live_elsewhere: "⇄",
    open_in_other_pane: "⇄",
};

/** Classes whose retry is safe to fire **automatically** (transient throttling). */
export function isTransient(code: AgentFailure["code"]): boolean {
    return code === "rate_limited" || code === "overloaded" || code === "network";
}

/** The resolved PaneRow descriptor for a failure (props for `<PaneRow>`). */
export interface FailureRow {
    sigil: string;
    title: string;
    meta: string;
    /**
     * "error" for every real failure. "active" (the accent-coloured left
     * border — the same `--accent-color` blue the deleted "Log in" bar
     * used) for the never-signed-in pre-launch case: an agent that has
     * simply not been signed in yet has not failed at anything, and
     * painting it red overstates it. "idle" (muted) for a lapsed failure.
     */
    accent: "error" | "active" | "idle";
    actions: PaneRowAction[];
    expanded: boolean;
    /** The title wraps even when the row has no labelled button. */
    wrap?: boolean;
    /** Human-readable explanation (rendered in the expanded body). */
    detail: string;
    /** Raw provider stderr/result tail (rendered in the expanded body). */
    stderrTail?: string;
}

/**
 * A transient failure whose retries are spent: one muted line saying how long ago, with Retry and
 * Dismiss. No error colour and no account action (it was never about the account); it goes with the next
 * completed turn or a Dismiss.
 */
function lapsedRow(f: AgentFailure, view: FailureViewState, on: FailureActions): FailureRow {
    return {
        sigil: ICON[f.code] ?? "⚠",
        title: `${f.title || t("failureRow.runFailed")} · ${view.agoLabel ?? t("failureRow.earlier")}`,
        meta: t("failureRow.noLongerRetrying"),
        accent: "idle",
        actions: [
            { glyph: "↻", label: t("myAgentsList.retry"), title: t("failureRow.rerunTitle"), disabled: view.retrying, onClick: on.retry },
            { close: true, title: t("notice.dismiss"), onClick: on.dismiss },
        ],
        expanded: false,
        detail: f.detail,
    };
}

/**
 * The recovery for a usage limit. A route out of credits is the route key's balance, not this agent's account:
 * switching or upgrading an account changes nothing, and Retry probes the route once credits are added (#47477).
 */
function usageLimitAction(f: AgentFailure, retry: PaneRowAction, openAccounts: PaneRowAction): PaneRowAction {
    if (f.title === ROUTE_CREDITS_TITLE) return retry;
    return { ...openAccounts, label: t("failureRow.accountsSwitch"), primary: true };
}

/** The row's meta line: the class, how the run ended, and what the pane is doing about it. */
function metaLine(f: AgentFailure, view: FailureViewState): string {
    const meta: string[] = [f.code];
    if (f.signal != null) meta.push(t("failureRow.signal", { signal: String(f.signal) }));
    else if (f.exitCode != null) meta.push(t("shellBlock.exit", { code: String(f.exitCode) }));
    if (f.retryable) meta.push(t("failureRow.retryable"));
    if (view.reconnectHint) meta.push(view.reconnectHint);
    // The message this pane refused is not lost: say so, and what it was.
    if (view.notSent) {
        const message = view.notSent.length > 60 ? `${view.notSent.slice(0, 57)}…` : view.notSent;
        meta.push(t(f.code === "auth" ? "failureRow.notSentSignIn" : "failureRow.notSent", { message }));
    }
    return meta.join(" · ");
}

/**
 * The row's one line, in plain words: a usage limit says when it lifts ("Out of quota until 3:10 AM, in 24 min"), a
 * transient failure being retried says how it is going ("..., tried 3 times, next in 60 s"). It is the title, which
 * wraps in a narrow pane; the meta line beside it does not.
 */
function rowTitle(f: AgentFailure, view: FailureViewState): string {
    if (f.code === "usage_limit" && view.quotaLine) return view.quotaLine;
    const title = f.title || t("failureRow.runFailed");
    if (view.autoRetryIn == null || (view.tries ?? 0) <= 0) return title;
    return t("failureRow.tried", { title, count: view.tries ?? 0, seconds: String(view.autoRetryIn) });
}

/** Srv's titles for failures where no sign-in was attempted: Hermes with no provider, or an agent with no account linked at spawn. */
export { NO_ACCOUNT_LINKED_TITLE, NOT_SIGNED_IN_TITLE };

/** Whether a sign-in was tried before this failure: not when it is the pane's own pre-launch row, nor a turn refused for lack of any
 *  sign-in (srv's "Not signed in" or "No account linked"), which is a first sign-in too: "Log in", not "Login Again". */
function signInTried(f: AgentFailure, view: FailureViewState): boolean {
    return (view.turnAttempted ?? true) && !(f.code === "auth" && (f.title === NOT_SIGNED_IN_TITLE || f.title === NO_ACCOUNT_LINKED_TITLE));
}

/** Whether a row of this class has a button that sends a refused message again (`failureToRow`'s actions). A message
 *  kept behind a row without one could never be sent, so the pane gives it back to the composer instead. */
export function rowCanSendKept(code: AgentFailure["code"]): boolean {
    return code !== "spawn_failure" && code !== "context_exceeded" && code !== "agent_deleted";
}

/** Copy error (SPEC_ERROR_COPY_EVERYWHERE_2026_09_24.md §4.4): next to the primary action, before "Details". */
function copyAction(f: AgentFailure, view: FailureViewState, on: FailureActions): PaneRowAction {
    const state = view.copyState ?? "idle";
    return {
        glyph: state === "copied" ? "✓" : state === "failed" ? "⚠" : "⧉",
        label: state === "copied" ? t("copyDetails.copied") : state === "failed" ? t("failureRow.copyFailed") : f.stderrTail ? t("copyDetails.copy") : t("inlineNode.copyError"),
        title: t("failureRow.copyTitle"),
        onClick: on.copyError,
    };
}

/** A message that was not sent: the reason, the way to its fix, and Dismiss. Retry only after a refused Retry: any other
 *  message is back in the box. */
function refusedRow(f: RefusedMessageFailure, view: FailureViewState, on: FailureActions): FailureRow {
    const actions: PaneRowAction[] = [];
    if (f.refused.settings) {
        actions.push({ icon: "gear", label: t("failureRow.openSettings"), title: t("failureRow.openSettingsTitle"), primary: true, onClick: on.openSettings });
    }
    if (f.refused.retry) {
        actions.push({ glyph: "↻", label: t("myAgentsList.retry"), title: t("failureRow.rerunTitle"), primary: !f.refused.settings, disabled: view.retrying, onClick: on.retry });
    }
    actions.push(copyAction(f, view, on));
    if (f.detail) {
        actions.push({
            glyph: view.expanded ? "▾" : "▸",
            label: view.expanded ? t("errorBanner.hideDetails") : t("installProgress.details"),
            title: t("failureRow.detailsTitle"),
            onClick: on.toggleDetails,
        });
    }
    actions.push({ close: true, title: t("notice.dismiss"), onClick: on.dismiss });
    // Wraps whatever its buttons: the title is the whole reason.
    return { sigil: "⚠", title: f.title, meta: "", accent: "error", actions, expanded: view.expanded, wrap: true, detail: f.detail };
}

/** Project a failure + view state + handlers into a PaneRow descriptor. */
export function failureToRow(f: AgentFailure, view: FailureViewState, on: FailureActions): FailureRow {
    if (isRefusedMessage(f)) return refusedRow(f, view, on);
    if (view.verdict === "lapsed") return lapsedRow(f, view, on);
    const turnAttempted = signInTried(f, view);

    const retryLabel = view.autoRetryIn != null ? t("failureRow.retryNowIn", { seconds: String(view.autoRetryIn) }) : t("failureRow.retryNow");
    const retry: PaneRowAction = {
        glyph: "↻", label: retryLabel, title: t("failureRow.rerunTitle"), primary: true,
        disabled: view.retrying, onClick: on.retry,
    };
    const openAccounts: PaneRowAction = {
        // The Connectors pane's own icon (its widget and AgentMux logo item).
        icon: "plug", label: t("failureRow.accounts"), title: t("failureRow.openAccounts"), onClick: on.openAccounts,
    };

    const actions: PaneRowAction[] = [];
    switch (f.code) {
        case "auth": {
            // "Use existing login" REMOVED 2026-08-31. It copied the user's
            // personal `~/.claude` credential into this agent, which defeated
            // per-channel isolation — see
            // `ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31`
            // #3. Every provider now recovers the same way: a real login, in
            // this channel. `canSeed` no longer branches the action list (it
            // only ever meant "provider is Claude"), so both arms collapse into
            // one.
            //
            // NOTE: this is a DIFFERENT thing from `bindCandidates` below —
            // that reuses an existing per-channel account (a real,
            // channel-local login someone already completed), not the raw
            // ambient `~/.claude` file. See
            // SPEC_AGENT_LOGIN_FLOW_TIGHTENING_2026_09_04.md §0.
            const bindCandidates = view.bindCandidates ?? [];
            // "Sign in with terminal" stays unconditionally — it's the only
            // working recovery for providers whose in-app OAuth can't
            // complete in-app (SPEC_HOST_CLI_LOGIN_CAPTURE_2026_06_20.md
            // §5.5). What "Use account…" replaces is "Connectors → Accounts",
            // and only when it actually has something to offer instead —
            // decided 2026-09-04, see the spec's §3 for the full rationale.
            const accountsOrBind: PaneRowAction =
                bindCandidates.length === 0
                    ? openAccounts
                    : {
                          icon: "plug",
                          label: bindCandidates.length === 1 ? t("failureRow.useNamed", { name: bindCandidates[0].name }) : t("failureRow.useAccount"),
                          title: t("failureRow.useAccountTitle"),
                          onClick: on.bindAccount,
                      };
            actions.push(
                {
                    glyph: "🔑",
                    // "Log in" for a never-signed-in agent, "Login Again" once a
                    // turn has actually run and been rejected. Before
                    // PLAN_LOGIN_CTA_SURFACE_CONSOLIDATION_2026_09_02 these were
                    // two separate widgets (a blue bar vs. this row) that could
                    // both be on screen at once, wired to the same relogin().
                    label: turnAttempted ? t("failureRow.loginAgain") : t("failureRow.logIn"),
                    title: turnAttempted
                        ? t("failureRow.loginAgainTitle")
                        : t("failureRow.logInTitle"),
                    primary: true,
                    onClick: on.loginAgain,
                },
                { glyph: "🖥", label: t("failureRow.signInTerminal"), title: t("failureRow.signInTerminalTitle"), onClick: on.loginViaTerminal },
                accountsOrBind,
            );
            break;
        }
        case "usage_limit":
            actions.push(usageLimitAction(f, retry, openAccounts));
            break;
        case "spawn_failure":
            // No `icon`: this isn't an account action, and PaneRow draws an icon in place of the glyph.
            actions.push({ ...openAccounts, icon: undefined, glyph: "🧩", label: t("failureRow.providerSetup"), title: t("failureRow.providerSetupTitle"), primary: true });
            break;
        case "rate_limited":
        case "overloaded":
        case "network":
            actions.push(retry);
            break;
        case "max_turns":
            actions.push({ ...retry, glyph: "▶", label: t("createPanel.install.continue") });
            break;
        case "context_exceeded":
            // Resuming a context-exceeded session just re-fails (the window is
            // still full), so the only real recovery is a fresh session.
            actions.push({
                glyph: "🆕", label: t("failureRow.newSession"), title: t("failureRow.newSessionTitle"),
                primary: true, onClick: on.newSession,
            });
            break;
        case "agent_deleted":
            // The pane's agent is gone (#3577): no Retry — every respawn is
            // refused the same way. Details + Dismiss only.
            break;
        case "live_elsewhere":
            // Another AgentMux instance on this host runs this agent. Retry is
            // refused identically while it does; the recovery is to take the
            // agent over — deliberately two clicks, since it stops the agent
            // over there (spec §4.6, D7).
            if (on.takeOver) {
                actions.push({
                    glyph: "⇄",
                    label: view.takingOver ? t("failureRow.takingOver") : view.takeoverArmed ? t("failureRow.confirmTakeOver") : t("browser.driven.takeOver"),
                    title: view.takeoverArmed
                        ? t("failureRow.takeOverConfirmTitle")
                        : t("failureRow.takeOverTitle"),
                    primary: true,
                    danger: !!view.takeoverArmed,
                    disabled: !!view.takingOver,
                    onClick: on.takeOver, operatorOnly: true,
                });
            }
            break;
        case "open_in_other_pane":
            // This agent runs in another pane of this AgentMux, so a Retry is refused identically. Go there
            // is free; Move here stops the agent in the other pane, so it takes two clicks like Take over.
            if (on.goThere) {
                actions.push({
                    glyph: "→",
                    label: t("failureRow.goThere"),
                    title: t("failureRow.goThereTitle"),
                    primary: !on.moveHere,
                    onClick: on.goThere,
                });
            }
            if (on.moveHere) {
                actions.push({
                    glyph: "⇄",
                    label: view.takingOver ? t("failureRow.moving") : view.takeoverArmed ? t("failureRow.confirmMoveHere") : t("failureRow.moveHere"),
                    title: view.takeoverArmed
                        ? t("failureRow.moveHereConfirmTitle")
                        : t("failureRow.moveHereTitle"),
                    primary: true,
                    danger: !!view.takeoverArmed,
                    disabled: !!view.takingOver,
                    onClick: on.moveHere, operatorOnly: true,
                });
            }
            break;
        default: // killed, no_output, unknown_non_zero, route_refused, account_refused
            actions.push({ ...retry, label: t("myAgentsList.retry") });
            break;
    }

    actions.push(copyAction(f, view, on));

    // Offer the expander whenever there's expandable content. The body always
    // carries `detail` (the explanation), so classes with no stderr tail (auth,
    // usage_limit, context_exceeded) still need a way to reveal it — gating only
    // on `stderrTail` left their explanation unreachable.
    if (f.detail || f.stderrTail) {
        actions.push({
            glyph: view.expanded ? "▾" : "▸",
            label: view.expanded ? t("errorBanner.hideDetails") : t("installProgress.details"),
            title: t("failureRow.detailsTitle"),
            onClick: on.toggleDetails,
        });
    }
    actions.push({ close: true, title: t("notice.dismiss"), onClick: on.dismiss });

    return {
        sigil: ICON[f.code] ?? "⚠",
        title: rowTitle(f, view),
        meta: metaLine(f, view),
        // Only the never-signed-in auth case is not an error — see FailureRow.accent.
        accent: f.code === "auth" && !turnAttempted ? "active" : "error",
        actions,
        expanded: view.expanded,
        detail: f.detail,
        stderrTail: f.stderrTail,
    };
}
