// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * agent-unavailable — the one state model for "this agent can't take a turn".
 *
 * One pure function, `resolveUnavailable`, turns the facts the pane already holds (the failure record,
 * its live verdict, srv's runtime row, the account, the spend card, the API's reachability, a revoked
 * account, the held messages) into ONE descriptor: a kind, a tone, a sigil, the exact title and
 * sentence, the one primary action, the secondaries, and the raw code for Details. The component
 * (`AgentUnavailablePanel`) and the hook (`useAgentUnavailable`) hold no rules of their own, so every
 * surface that says "can't run" says it with the same words.
 *
 * No hooks, no store: the states are derived on every read, so a fix in Connectors, a reset passing or
 * a clean turn flips the descriptor in every window at once (`SPEC_AGENT_UNAVAILABLE_PANEL_2026_12_12` §4).
 * `t()` is called here so the one wording table in §6 lives in exactly one place; the hook calls this
 * inside a memo, so a language change re-renders the panel like any other `t()`.
 */

import type { AgentFailure } from "@/types/rpc/AgentFailure";
import type { AgentRuntimeState } from "@/types/rpc/AgentRuntimeState";
import { t } from "@/app/i18n/i18n";
import { keyServiceLabel } from "../flows/login-key-label";
import { NO_ACCOUNT_LINKED_TITLE, NOT_SIGNED_IN_TITLE, ROUTE_CREDITS_TITLE, formatResetTime, isUnusableRoute, keyWasRefused } from "@/app/store/agent-unavailable";
import { inLabel, type FailureVerdict } from "../failure/failure-verdict";
import type { HeldInput } from "../offline/offline-input";
import { refusesNothing } from "../spend-stopped";

/** The block meta key a dismissal is written under: `{kind, at}`, so it holds in every window. */
export const UNAVAILABLE_DISMISSED_META_KEY = "agent:unavailable_dismissed";

/** The block meta key that says whether the agent should be running (`running` / `stopped`). */
export const DESIRED_META_KEY = "agent:desired";

/** A blocking state must hold this long before the panel appears: a one-second blip never flashes. */
export const PANEL_DEBOUNCE_MS = 1500;

/** Every state the panel can be in. `none` is the absence of one. */
export type UnavailableKind =
    | "none"
    | "keyring_locked"
    | "cant_start"
    | "stopped"
    | "no_account"
    | "sign_in_expired"
    | "signed_out"
    | "route_credits"
    | "route_refused"
    | "account_refused"
    | "out_of_quota"
    | "spend_cap"
    | "api_offline"
    | "account_removed"
    | "moved"
    | "held_waiting";

/** The action the person can take from the panel. The hook binds each id to its real command. */
export type UnavailableActionId =
    | "unlock_keyring"
    | "start"
    | "try_again"
    | "try_key"
    | "sign_in"
    | "sign_in_again"
    | "sign_in_claude"
    | "sign_in_terminal"
    | "use_account"
    | "switch_to"
    | "switch_account"
    | "add_account"
    | "use_cloud_project"
    | "open_accounts"
    | "upgrade_plan"
    | "open_settings"
    | "raise_cap"
    | "reset_spend"
    | "retry_now"
    | "stop_retrying"
    | "send_now"
    | "copy_details"
    | "details"
    | "dismiss"
    | "undo"
    | "open_my_agents";

/** The panel's accent. The word and the sigil carry the meaning; the accent only reinforces it. */
export type UnavailableTone = "error" | "warning" | "accent" | "neutral";

/** The facts, as the pane holds them (see `useAgentUnavailable` for where each comes from). */
export interface UnavailableFacts {
    now: number;
    /** The pane waits for the system keyring to be unlocked before it starts its agent (`keyring-wait.ts`). */
    keyringLocked?: boolean;
    /** The provider's display name ("Claude", "Codex", …). */
    provider: string;
    /** The pane's failure record, if any. */
    failure: {
        code: AgentFailure["code"];
        title?: string;
        detail?: string;
        stderrTail?: string;
        resetsAtMs?: number;
        limitWindow?: string;
        turnAttempted: boolean;
        at: number;
    } | null;
    /** `useAgentFailure`'s verdict for that record: only an `active` failure may block. */
    verdict: FailureVerdict | null;
    /** srv's row for this agent: `blocked` is why a start would be refused now. */
    runtime: {
        state?: AgentRuntimeState;
        desired?: string;
        blocked?: string;
        resetsAt?: number;
    } | null;
    /** The identity account linked for this agent's provider, if any. */
    account: { linked: boolean; label?: string; status?: string; keyService?: string } | null;
    /** The pane's launch says the provider is not signed in (`loginStatus() === "unauthenticated"`). */
    signedOut: boolean;
    /** Other signed-in accounts this agent could switch to. */
    candidates: Array<{ id: string; label: string }>;
    /** The accounts "Use an existing account…" can adopt; may include the linked account while signed out. */
    bindCandidates: Array<{ id: string; label: string }>;
    /** The in-app sign-in can add an account for this provider. */
    canAddAccount: boolean;
    /** An agent or route daily spend cap is reached. */
    spend: { at: number; scope: "agent" | "route"; spent: number; cap: number; route?: string; routeId?: string } | null;
    /** The model API: down, degraded, or the CLI/srv is retrying (optionally because the provider answered busy). */
    api: { offline: boolean; degraded: boolean; retrying: boolean; retryBusy?: boolean; retryInMs?: number };
    /** The identity accounts this agent was running on that were deleted or unlinked, by provider. */
    accountRemoved: string[];
    /** AgentMux moved the agent to another account after a failover. */
    moved: { to: string; from?: string; fromId?: string } | null;
    /** Messages waiting: the pane's held messages, plus the ones AgentMux holds for it. */
    waiting: number;
    /**
     * The pane's own held messages, when the facts separate them out. The held-waiting state is
     * about those: they are the ones with Send now / Cancel controls here. Falls back to
     * `waiting` for facts built without it.
     */
    heldHere?: number;
    /** The stream dropped: nothing on screen is current, so the panel yields. */
    disconnected: boolean;
    /** The sign-in flow is running: it has its own card, so the panel yields. */
    signInFlowRunning: boolean;
    /** A dismissal written to block meta, if the stored kind still matches. */
    dismissed: { kind?: string; at?: number } | null;
    /** A container or headless agent: the sign-in opens in a browser, with no display of its own. */
    containerOrHeadless: boolean;
    /** A Claude agent in a container: its sign-in is the container's own, run from this pane. */
    containerClaude?: boolean;
    /** An Antigravity agent signed in with a Google Workspace (or other managed-domain) account: its default plan is a starter quota. */
    workspaceAccount?: boolean;
    /** A turn of this agent is currently running (`workingFromPhase(turnPhase)`). */
    turnRunning?: boolean;
    /** Whether the held queue will go out on its own once the running turn ends. */
    heldAutoReleases?: boolean;
}

/** What the panel needs to take a Google Cloud project: the form under the sentence and what it does (Antigravity's business route). */
export interface CloudProjectForm {
    open: boolean;
    busy: boolean;
    onSubmit: (project: string) => void;
    onCancel: () => void;
}

/** The resolved descriptor: everything the panel draws, and nothing it has to decide. */
export interface UnavailableDescriptor {
    kind: Exclude<UnavailableKind, "none">;
    tone: UnavailableTone;
    sigil: string;
    title: string;
    sentence: string;
    /** One more sentence for a container or headless agent's sign-in states. */
    sentenceSuffix?: string;
    /** The Details body's explanation, when the sentence does not explain enough. */
    detail?: string;
    /** The exact reset, as a local date and zone, for the time's tooltip and Details. */
    resetExact?: string;
    /** The reset in unix ms, when one is known. */
    resetAtMs?: number;
    /** The raw technical line for Details (never the headline), such as `usage_limit · seven_day`. */
    codeLine?: string;
    /** The failure's own detail, shown in Details. */
    rawDetail?: string;
    stderrTail?: string;
    /** The one primary action, when the state has one (omitted for held_waiting while a turn runs). */
    primary?: UnavailableActionId;
    secondaries: UnavailableActionId[];
    /** Why `cant_start` cannot start yet. */
    blockedReason?: string;
    /** The one candidate a direct "Switch to …" primary targets. */
    switchTo?: string;
    switchToId?: string;
    dismissible: boolean;
    /** How many messages wait for it: the pane's held ones plus the ones AgentMux holds. */
    waiting: number;
    /** The value stored in the dismissal meta; a different value is a new state. */
    dismissKey: string;
}

/** One button the panel draws: its label is resolved, its click is bound. */
export interface UnavailableAction {
    id: UnavailableActionId;
    label: string;
    /** The full value behind a label that was cut for width. */
    title?: string;
    disabled?: boolean;
    close?: boolean;
    /** Why only the person may press it: an agent's UI tool is refused. */
    operatorOnly?: string;
    onClick: (e?: MouseEvent) => void;
}

/** Everything the panel draws and acts on, resolved by `useAgentUnavailable`. */
export interface AgentUnavailableView {
    descriptor: UnavailableDescriptor;
    /** The primary first, then the secondaries in display order. */
    actions: UnavailableAction[];
    primary?: UnavailableAction;
    /** The pane's held messages: the panel's waiting chip and list. */
    held: HeldInput[];
    /** Messages waiting for this agent, for the chip. */
    waiting: number;
    expanded: boolean;
    copyState: "idle" | "copied" | "failed";
    /** A command the pane ran that srv refused (Start, Raise cap, Reset today), shown under the buttons. */
    refused?: string;
    startBusy: boolean;
    /** Present when the state can take a Google Cloud project (a Workspace account on Antigravity). */
    cloudProject?: CloudProjectForm;
    /** Omitted on held_waiting while a turn is running, so Send now cannot interrupt an active turn; still present on other panels (such as retry/offline). */
    onSendNow?: () => void;
    onCancelHeld: (id: string) => void;
    onDismiss: () => void;
}

/** i18n key per action, for the hook to resolve with `t()`. */
export const ACTION_LABEL_KEY: Record<UnavailableActionId, string> = {
    unlock_keyring: "muxbusDelivery.unlock",
    start: "unavailable.action.start",
    try_again: "unavailable.action.tryAgain",
    try_key: "unavailable.action.tryAgain",
    sign_in: "unavailable.action.signIn",
    sign_in_again: "unavailable.action.signInAgain",
    sign_in_claude: "unavailable.action.signInToClaude",
    sign_in_terminal: "unavailable.action.signInWithTerminal",
    use_account: "unavailable.action.useAccount",
    switch_to: "unavailable.action.switchTo",
    switch_account: "unavailable.action.switchAccount",
    add_account: "unavailable.action.addAnotherAccount",
    use_cloud_project: "unavailable.action.useCloudProject",
    open_accounts: "unavailable.action.openAccounts",
    upgrade_plan: "unavailable.action.upgradePlan",
    open_settings: "unavailable.action.openSettings",
    raise_cap: "unavailable.action.raiseCap",
    reset_spend: "unavailable.action.resetToday",
    retry_now: "unavailable.action.retryNow",
    stop_retrying: "unavailable.action.stopRetrying",
    send_now: "unavailable.action.sendNow",
    copy_details: "unavailable.action.copyDetails",
    details: "unavailable.action.details",
    dismiss: "unavailable.action.dismiss",
    undo: "unavailable.action.undo",
    open_my_agents: "unavailable.action.openMyAgents",
};

/** The classes a failure row no longer draws: the panel is that row now. */
export function isAbsorbedFailure(code: AgentFailure["code"] | null | undefined): boolean {
    return code === "auth" || code === "usage_limit" || code === "route_refused" || code === "account_refused";
}

/** `five_hour` → "5-hour"; `seven_day` → "weekly"; anything unknown is a plain "quota". */
export function windowWords(limitWindow: string | null | undefined): string {
    if (limitWindow === "five_hour") return t("unavailable.window.fiveHour");
    if (limitWindow === "seven_day") return t("unavailable.window.weekly");
    if (limitWindow === "monthly") return t("unavailable.window.monthly");
    return t("unavailable.window.quota");
}

/** `$12.50`, or `$50` for a whole number: money as the person reads it. */
export function money(value: number): string {
    return `$${Number.isInteger(value) ? value : value.toFixed(2)}`;
}

/** The exact reset with its date and time zone ("Monday, December 15, 2025 at 6:00 PM PST"). */
export function exactResetLabel(atMs: number): string {
    // dateStyle/timeStyle cannot be combined with timeZoneName, so the parts are spelled out.
    return new Intl.DateTimeFormat(undefined, {
        weekday: "long",
        year: "numeric",
        month: "long",
        day: "numeric",
        hour: "numeric",
        minute: "2-digit",
        timeZoneName: "short",
    }).format(new Date(atMs));
}

/** The small raw code line in Details: `usage_limit · seven_day · reset 2026-12-15T02:00:00Z`. */
export function codeLineOf(
    failure: UnavailableFacts["failure"],
    extraResetMs?: number
): string | undefined {
    const resets = failure?.resetsAtMs ?? extraResetMs;
    const code = failure?.code ?? (resets ? "usage_limit" : undefined);
    if (!code) return undefined;
    const parts: string[] = [code];
    if (failure?.limitWindow) parts.push(failure.limitWindow);
    if (typeof resets === "number" && Number.isFinite(resets) && resets > 0) parts.push(`reset ${new Date(resets).toISOString()}`);
    return parts.join(" · ");
}

const ACCOUNT_SIGN_IN_NEEDED = new Set(["needs_reauth", "expired", "invalid"]);

/** A "not signed in" record: from before any turn, or for want of a sign-in to use. No provider refused anything. */
function nothingRefused(failure: { turnAttempted?: boolean; title?: string }): boolean {
    return failure.turnAttempted === false || failure.title === NOT_SIGNED_IN_TITLE || failure.title === NO_ACCOUNT_LINKED_TITLE;
}

function notStarted(f: UnavailableFacts): boolean {
    return f.verdict === "active" && f.failure?.code === "auth" && nothingRefused(f.failure);
}

/** The account is an API key the provider refused: marked so, or refused on a turn. A key is replaced, never signed in again. */
function keyRejected(kind: UnavailableKind, f: UnavailableFacts): boolean {
    if (!f.account?.keyService || (kind !== "sign_in_expired" && kind !== "signed_out")) return false;
    return keyWasRefused(f.account.status, f.verdict === "active" ? f.failure : null);
}

/** Only a turn was refused: the account still reads good, so the key may work again without being pasted anew. */
const refusedOnATurnOnly = (f: UnavailableFacts): boolean => f.account?.status !== "invalid" && f.account?.status !== "expired";

/** Who issued the key, as a person says it ("Anthropic"), never the harness that runs on it. */
const keyIssuer = (f: UnavailableFacts): string => keyServiceLabel(f.account?.keyService ?? "");

/** The key that stops this pane, or null: what the composer chip and the composer go by, the same rule as the panel. */
export function rejectedKeyOf(f: UnavailableFacts): { name: string; service: string } | null {
    const kind = resolveUnavailable(f)?.kind ?? "none";
    return keyRejected(kind, f) ? { name: f.account?.label ?? "", service: keyIssuer(f) } : null;
}

function containerSuffix(f: UnavailableFacts): string | undefined {
    return f.containerOrHeadless ? t("unavailable.sentence.containerSignIn") : undefined;
}

/** A container Claude agent that needs a sign-in, whichever way srv names it; undefined for every other state. */
function containerSentence(kind: Exclude<UnavailableKind, "none">, f: UnavailableFacts): { sentence: string; suffix?: string } | undefined {
    if (!f.containerClaude || (kind !== "signed_out" && kind !== "sign_in_expired") || keyRejected(kind, f)) return undefined;
    return { sentence: t("unavailable.sentence.containerNotSignedIn") };
}

/** The one sentence for a state, with every placeholder filled. */
function sentenceFor(kind: Exclude<UnavailableKind, "none">, f: UnavailableFacts): { sentence: string; suffix?: string } {
    const provider = f.provider;
    switch (kind) {
        case "cant_start":
            return { sentence: t("unavailable.sentence.cantStart", { reason: f.runtime?.blocked ?? "" }) };
        case "stopped":
            return { sentence: t("unavailable.sentence.stopped") };
        case "no_account":
            return {
                sentence: t("unavailable.sentence.noAccount", { provider }),
                suffix: containerSuffix(f),
            };
        case "sign_in_expired":
            return {
                sentence: keyRejected(kind, f) ? t("unavailable.sentence.keyRejected", { provider: keyIssuer(f) }) : t("unavailable.sentence.signInExpired", { provider }),
                suffix: containerSuffix(f),
            };
        case "signed_out":
            if (keyRejected(kind, f)) return { sentence: t("unavailable.sentence.keyRejected", { provider: keyIssuer(f) }), suffix: containerSuffix(f) };
            return {
                sentence: t(notStarted(f) ? "unavailable.sentence.notSignedIn" : "unavailable.sentence.signedOut", { provider }),
                suffix: containerSuffix(f),
            };
        case "route_credits":
            return { sentence: t("unavailable.sentence.routeCredits") };
        case "route_refused":
            return { sentence: t(isUnusableRoute(f.failure) ? "unavailable.sentence.routeUnusable" : "unavailable.sentence.routeRefused") };
        case "account_refused":
            return { sentence: t(isNoLicense(f.failure) ? "unavailable.sentence.noLicense" : "unavailable.sentence.notEligible") };
        case "out_of_quota": {
            const resets = f.failure?.resetsAtMs ?? f.runtime?.resetsAt;
            const known = typeof resets === "number" && Number.isFinite(resets) && resets > f.now;
            const window = windowWords(f.failure?.limitWindow);
            // A Workspace account's own plan is the free starter quota: say so, and where the real use is.
            if (f.workspaceAccount) {
                return {
                    sentence: known
                        ? t("unavailable.sentence.starterQuota", { time: formatResetTime(resets!, f.now), in: inLabel(resets!, f.now) })
                        : t("unavailable.sentence.starterQuotaNoReset"),
                };
            }
            if (!known) {
                return { sentence: t("unavailable.sentence.outOfQuotaNoReset", { window }) };
            }
            return {
                sentence: t("unavailable.sentence.outOfQuota", {
                    window,
                    time: formatResetTime(resets!, f.now),
                    in: inLabel(resets!, f.now),
                }),
            };
        }
        case "spend_cap": {
            const spend = f.spend ?? { at: 0, scope: "agent" as const, spent: 0, cap: 0 };
            if (spend.scope === "route") {
                return { sentence: t("unavailable.sentence.spendCapRoute", { route: spend.route ?? t("unavailable.sentence.thisRoute") }) };
            }
            const key = refusesNothing(spend.routeId) ? "unavailable.sentence.spendCapUnrefused" : "unavailable.sentence.spendCap";
            return { sentence: t(key, { spent: money(spend.spent), cap: money(spend.cap) }) };
        }
        case "api_offline":
            if (isBusyRetry(f)) {
                const wait = typeof f.api.retryInMs === "number" && Number.isFinite(f.api.retryInMs) && f.api.retryInMs > 0
                    ? retryWaitLabel(f.api.retryInMs)
                    : null;
                return {
                    sentence: wait
                        ? t("unavailable.sentence.apiBusy", { in: wait })
                        : t("unavailable.sentence.apiBusySoon"),
                };
            }
            return {
                sentence: f.api.degraded && !f.api.offline
                    ? t("unavailable.sentence.apiDegraded", { provider })
                    : t("unavailable.sentence.apiOffline", { provider }),
            };
        case "account_removed":
            return { sentence: t("unavailable.sentence.accountRemoved") };
        case "moved":
            return {
                sentence: t("unavailable.sentence.moved", { account: f.moved?.to ?? "", previous: f.moved?.from ?? "" }),
            };
        case "held_waiting":
            if (f.turnRunning) {
                const count = f.heldHere ?? f.waiting;
                if (f.heldAutoReleases === false) {
                    return {
                        sentence: t(count === 1 ? "unavailable.sentence.heldWaitingManualOne" : "unavailable.sentence.heldWaitingManualMany"),
                    };
                }
                return {
                    sentence: t(count === 1 ? "unavailable.sentence.heldWaitingTurnOne" : "unavailable.sentence.heldWaitingTurnMany"),
                };
            }
            return { sentence: t("unavailable.sentence.heldWaiting") };
        case "keyring_locked":
            return { sentence: t("unavailable.sentence.keyringLocked") };
    }
}

/** Everything a descriptor has besides the three fields every state shares. */
type DescribedState = Omit<UnavailableDescriptor, "kind" | "sentence" | "sentenceSuffix" | "waiting">;

/** The two states about the agent's process rather than an account, a route or the API. */
function describeLifecycle(kind: "cant_start" | "stopped", f: UnavailableFacts): DescribedState {
    const failure = f.failure;
    if (kind === "cant_start") {
        return {
            tone: "warning",
            sigil: "▲",
            title: t("unavailable.title.cantStart"),
            blockedReason: f.runtime?.blocked,
            primary: "try_again",
            secondaries: ["open_my_agents", "details"],
            dismissible: false,
            dismissKey: `cant_start:${f.runtime?.blocked ?? ""}`,
        };
    }
    return {
        tone: "neutral",
        sigil: "■",
        title: t("unavailable.title.stopped"),
        primary: "start",
        secondaries: [],
        dismissible: false,
        dismissKey: `stopped:${failure?.at ?? ""}`,
    };
}

/** No account, a sign-in that expired, and a provider that refused the sign-in. */
function describeAccount(kind: "no_account" | "sign_in_expired" | "signed_out", f: UnavailableFacts): DescribedState {
    const failure = f.failure;
    // The button runs onBindAccount, so offer it for the accounts that action can actually adopt:
    // while signed out the linked account is one of them, though it is not a switch candidate.
    const useAccount = f.bindCandidates.length > 0 ? (["use_account"] as UnavailableActionId[]) : [];
    if (kind === "no_account") {
        return {
            tone: "accent",
            sigil: "🔑",
            title: t("unavailable.title.noAccount"),
            primary: "sign_in",
            secondaries: [...useAccount, "open_accounts", "dismiss"],
            detail: t("unavailable.detail.noAccount", { provider: f.provider }),
            dismissible: true,
            dismissKey: `no_account:${failure?.at ?? ""}`,
            ...(failure?.stderrTail ? { stderrTail: failure.stderrTail } : {}),
        };
    }
    // A key is not signed in again: it is replaced, in Connectors.
    if (keyRejected(kind, f)) {
        // The composer holds messages while the key is rejected, and Try again is on this card: it can't be dismissed.
        const turnOnly = refusedOnATurnOnly(f);
        return {
            tone: "warning",
            sigil: "🔑",
            title: t("unavailable.title.keyRejected"),
            primary: "open_accounts",
            secondaries: [...useAccount, ...((turnOnly ? ["try_key", "details"] : ["details", "dismiss"]) as UnavailableActionId[])],
            detail: t(turnOnly ? "unavailable.detail.keyRefused" : "unavailable.detail.keyRejected", { provider: keyIssuer(f) }),
            codeLine: codeLineOf(failure),
            dismissible: !turnOnly,
            dismissKey: `key_rejected:${failure?.at ?? ""}`,
            ...(failure?.detail ? { rawDetail: failure.detail } : {}),
        };
    }
    // A container Claude agent is "not signed in" either way: its container may never have had a sign-in to expire.
    const signedOut = kind === "signed_out" || !!f.containerClaude;
    const signedOutDetail = f.containerClaude
        ? "unavailable.detail.containerSignedOut"
        : notStarted(f) ? "unavailable.detail.notSignedIn" : "unavailable.detail.signedOut";
    return {
        tone: signedOut ? "error" : "warning",
        sigil: "🔑",
        title: t(signedOut ? "unavailable.title.signedOut" : "unavailable.title.signInExpired"),
        primary: f.containerClaude ? "sign_in_claude" : "sign_in_again",
        secondaries: [
            ...useAccount,
            ...(signedOut ? (["sign_in_terminal", "copy_details"] as UnavailableActionId[]) : []),
            "details",
            "dismiss",
        ],
        detail: t(signedOut ? signedOutDetail : "unavailable.detail.signInExpired", { provider: f.provider }),
        codeLine: codeLineOf(failure),
        dismissible: true,
        dismissKey: `${kind}:${failure?.at ?? ""}`,
        ...(failure?.detail ? { rawDetail: failure.detail } : {}),
        ...(failure?.stderrTail ? { stderrTail: failure.stderrTail } : {}),
    };
}

/** The model route running out of credits, and the route refusing the request. */
function describeRoute(kind: "route_credits" | "route_refused", f: UnavailableFacts): DescribedState {
    const failure = f.failure;
    if (kind === "route_refused" && isUnusableRoute(failure)) return describeUnusableRoute(f);
    const resets = failure?.resetsAtMs ?? f.runtime?.resetsAt;
    const credits = kind === "route_credits";
    return {
        tone: "error",
        sigil: credits ? "💳" : "🚧",
        title: t(credits ? "unavailable.title.routeCredits" : "unavailable.title.routeRefused"),
        primary: "open_accounts",
        secondaries: ["retry_now", "copy_details", "details", "dismiss"],
        codeLine: codeLineOf(failure),
        dismissible: true,
        dismissKey: credits ? `route_credits:${resets ?? failure?.at ?? ""}` : `route_refused:${failure?.at ?? ""}`,
        ...(failure?.detail ? { rawDetail: failure.detail } : {}),
        ...(failure?.stderrTail ? { stderrTail: failure.stderrTail } : {}),
    };
}

/** A saved model route srv can't use: the fix is a pick in the model menu, so no account or key is offered. */
function describeUnusableRoute(f: UnavailableFacts): DescribedState {
    const failure = f.failure;
    // What srv adds for a route's own refusal ("... once the route allows it") says nothing true of this one.
    const detail = failure?.detail?.split(" This agent runs on a model route")[0];
    return {
        tone: "error",
        sigil: "🚧",
        title: t("unavailable.title.routeUnusable"),
        primary: "details",
        secondaries: ["copy_details", "dismiss"],
        codeLine: codeLineOf(failure),
        dismissible: true,
        dismissKey: `route_unusable:${failure?.at ?? ""}`,
        ...(detail ? { rawDetail: detail } : {}),
    };
}

/** The title srv gives a used-up quota of an Antigravity agent on a Google Workspace account (failure.rs `STARTER_QUOTA_TITLE`). */
export const STARTER_QUOTA_TITLE = "Antigravity starter quota used up";

/** The failure's title srv gives a refusal for lack of a license (failure.rs `ACCOUNT_NO_LICENSE_TITLE`): the other account refusal is "not eligible". */
const NO_LICENSE_TITLE = "No Antigravity license for this account";

function isNoLicense(failure: UnavailableFacts["failure"]): boolean {
    return failure?.title === NO_LICENSE_TITLE;
}

/** The provider refused the account, not the sign-in: the fix is with the account's admin, or another account. Never a sign-in. */
function describeAccountRefused(f: UnavailableFacts): DescribedState {
    const failure = f.failure;
    return {
        tone: "error",
        sigil: "🏢",
        title: t(isNoLicense(failure) ? "unavailable.title.noLicense" : "unavailable.title.notEligible"),
        primary: f.canAddAccount ? "add_account" : "open_accounts",
        secondaries: [
            ...(f.workspaceAccount ? (["use_cloud_project"] as UnavailableActionId[]) : []),
            ...(f.canAddAccount ? (["open_accounts"] as UnavailableActionId[]) : []),
            "copy_details",
            "details",
            "dismiss",
        ],
        ...(failure?.detail ? { detail: failure.detail } : {}),
        codeLine: codeLineOf(failure),
        dismissible: true,
        dismissKey: `account_refused:${failure?.at ?? ""}`,
        ...(failure?.detail ? { rawDetail: failure.detail } : {}),
        ...(failure?.stderrTail ? { stderrTail: failure.stderrTail } : {}),
    };
}

/** A plan window used up: the account it can move to decides the primary. */
function describeQuota(f: UnavailableFacts): DescribedState {
    const failure = f.failure;
    const candidates = f.candidates;
    const resets = failure?.resetsAtMs ?? f.runtime?.resetsAt;
    const known = typeof resets === "number" && Number.isFinite(resets) && resets > f.now;
    const primary: UnavailableActionId = f.workspaceAccount
        ? "use_cloud_project"
        : candidates.length === 1
          ? "switch_to"
          : candidates.length > 1
            ? "switch_account"
            : f.canAddAccount
              ? "add_account"
              : "upgrade_plan";
    const secondaries: UnavailableActionId[] = [];
    // The Workspace account's own way out is the business route; another account is the next one.
    if (f.workspaceAccount) secondaries.push(...(candidates.length === 1 ? (["switch_to"] as const) : candidates.length > 1 ? (["switch_account"] as const) : []));
    if (f.canAddAccount && primary !== "add_account") secondaries.push("add_account");
    secondaries.push("open_accounts");
    if (primary !== "upgrade_plan" && !f.workspaceAccount) secondaries.push("upgrade_plan");
    secondaries.push("copy_details", "details", "dismiss");
    return {
        tone: "error",
        sigil: "⏳",
        title: t("unavailable.title.outOfQuota"),
        primary,
        secondaries,
        ...(candidates.length === 1 ? { switchTo: candidates[0].label, switchToId: candidates[0].id } : {}),
        ...(known ? { resetAtMs: resets, resetExact: exactResetLabel(resets!) } : {}),
        codeLine: codeLineOf(failure, known ? resets : undefined),
        dismissible: true,
        dismissKey: `out_of_quota:${known ? resets : failure?.at ?? ""}`,
        ...(failure?.detail ? { rawDetail: failure.detail } : {}),
        ...(failure?.stderrTail ? { stderrTail: failure.stderrTail } : {}),
    };
}

/** A daily cap reached: the agent's own, or its route's. */
function describeSpend(f: UnavailableFacts): DescribedState {
    const spend = f.spend ?? { at: 0, scope: "agent" as const, spent: 0, cap: 0 };
    const agentScope = spend.scope === "agent";
    return {
        tone: "warning",
        sigil: "💳",
        title: t(agentScope ? "unavailable.title.spendCap" : "unavailable.title.spendCapRoute"),
        primary: agentScope ? "raise_cap" : "open_settings",
        // A day read from a harness's logs can't be zeroed (srv turns a reset down), so it is not offered. Nor are Details: the
        // figures are in the sentence, and a spend card has nothing else to show.
        secondaries: [...(agentScope && !refusesNothing(spend.routeId) ? (["reset_spend"] as UnavailableActionId[]) : []), "dismiss"],
        dismissible: true,
        dismissKey: `spend_cap:${spend.scope}:${spend.cap}:${spend.at}`,
    };
}

function isBusyRetry(f: UnavailableFacts): boolean {
    return f.api.retrying && !f.api.offline && !!f.api.retryBusy;
}

/** "a few seconds", "about 30 s", "about 2 min": how long until AgentMux sends a busy turn again. */
function retryWaitLabel(ms: number): string {
    const secs = Math.max(1, Math.round(ms / 1000));
    if (secs < 10) return t("unavailable.retryWait.fewSeconds");
    if (secs < 60) {
        const rounded = Math.round(secs / 5) * 5;
        return rounded >= 60 ? t("unavailable.retryWait.minutes", { count: 1 }) : t("unavailable.retryWait.seconds", { count: rounded });
    }
    const mins = Math.max(1, Math.round(secs / 60));
    return t("unavailable.retryWait.minutes", { count: mins });
}

/** The model API down, degraded, or being retried. */
function describeApi(f: UnavailableFacts): DescribedState {
    const failure = f.failure;
    const busy = isBusyRetry(f);
    return {
        tone: "warning",
        sigil: "☁",
        title: t(busy ? "unavailable.title.apiBusy" : "unavailable.title.apiOffline", { provider: f.provider }),
        // Retry now is the state's one action (spec §7, row 10); what it does depends on the source: a
        // failed turn is sent again, a connectivity-only outage lifts the hold.
        primary: f.api.retrying ? "stop_retrying" : "retry_now",
        secondaries: ["copy_details", "details", "dismiss"],
        dismissible: true,
        dismissKey: `api_offline:${f.api.offline ? "offline" : f.api.degraded ? "degraded" : busy ? "busy" : "retrying"}:${failure?.at ?? ""}`,
        ...(failure?.detail ? { rawDetail: failure.detail } : {}),
        ...(failure?.stderrTail ? { stderrTail: failure.stderrTail } : {}),
    };
}

/** The identity account deleted or unlinked under the pane. */
function describeRemoved(f: UnavailableFacts): DescribedState {
    return {
        tone: "warning",
        sigil: "👤",
        title: t("unavailable.title.accountRemoved"),
        primary: "sign_in",
        secondaries: ["details", "dismiss"],
        dismissible: true,
        dismissKey: `account_removed:${f.accountRemoved.join(",")}`,
    };
}

/** AgentMux moved the agent to another account after a failover. */
function describeMoved(f: UnavailableFacts): DescribedState {
    // Undo is offered only while the account it came from is still a candidate: signed in, same
    // provider, and not itself in an open limit episode (spec §6 note).
    const canUndo = !!f.moved?.fromId && f.candidates.some((c) => c.id === f.moved?.fromId);
    return {
        tone: "accent",
        sigil: "→",
        title: t("unavailable.title.moved", { account: f.moved?.to ?? "" }),
        primary: canUndo ? "undo" : "switch_account",
        secondaries: ["details", "dismiss"],
        dismissible: true,
        dismissKey: `moved:${f.moved?.to ?? ""}:${f.moved?.from ?? ""}`,
    };
}

/**
 * Nothing else is wrong, but messages written while the agent couldn't be reached are still
 * held here (a rejected or unconfirmed send stays queued after the API is back). The panel is
 * the only place they can be seen, sent now or cancelled, so it stays for them alone.
 */
function describeHeld(f: UnavailableFacts): DescribedState {
    if (f.turnRunning) {
        return {
            tone: "neutral",
            sigil: "✉",
            title: t("unavailable.title.heldWaiting"),
            secondaries: [],
            dismissible: false,
            dismissKey: "held_waiting:turn",
        };
    }
    return {
        tone: "neutral",
        sigil: "✉",
        title: t("unavailable.title.heldWaiting"),
        primary: "send_now",
        secondaries: ["details"],
        dismissible: false,
        dismissKey: "held_waiting",
    };
}

/** The keyring that holds the key of the pane's environment is locked. */
function describeKeyring(): DescribedState {
    return {
        tone: "warning",
        sigil: "▲",
        title: t("unavailable.title.keyringLocked"),
        primary: "unlock_keyring",
        secondaries: [],
        dismissible: false,
        dismissKey: "keyring_locked",
    };
}

function describe(kind: Exclude<UnavailableKind, "none">, f: UnavailableFacts): UnavailableDescriptor {
    const { sentence, suffix } = containerSentence(kind, f) ?? sentenceFor(kind, f);
    const base = {
        kind,
        sentence,
        waiting: f.waiting,
        ...(suffix ? { sentenceSuffix: suffix } : {}),
    };
    const state =
        kind === "keyring_locked"
            ? describeKeyring()
            : kind === "cant_start" || kind === "stopped"
            ? describeLifecycle(kind, f)
            : kind === "no_account" || kind === "sign_in_expired" || kind === "signed_out"
              ? describeAccount(kind, f)
              : kind === "route_credits" || kind === "route_refused"
                ? describeRoute(kind, f)
                : kind === "account_refused"
                  ? describeAccountRefused(f)
                  : kind === "out_of_quota"
                  ? describeQuota(f)
                  : kind === "spend_cap"
                    ? describeSpend(f)
                    : kind === "api_offline"
                      ? describeApi(f)
                      : kind === "account_removed"
                        ? describeRemoved(f)
                        : kind === "moved"
                          ? describeMoved(f)
                          : describeHeld(f);
    return { ...base, ...state };
}

/**
 * The one state that wins for these facts, or `null` when the agent can take a turn. The order is the
 * approved precedence (`SPEC_AGENT_UNAVAILABLE_PANEL_2026_12_12` §4.3); a state a live fact no longer
 * supports is simply not returned, which is how the panel heals without a click.
 */
export function resolveUnavailable(f: UnavailableFacts): UnavailableDescriptor | null {
    // The sign-in card and the disconnect banner own these moments: the panel would repeat them.
    if (f.signInFlowRunning || f.disconnected) return null;

    // Nothing else can be checked, or started, until the pane's environment opens.
    if (f.keyringLocked) return describe("keyring_locked", f);

    const failure = f.failure && f.verdict === "active" ? f.failure : null;
    const runtime = f.runtime;

    // 1. A message waits and srv says a start would be refused now.
    if (runtime?.blocked && f.waiting > 0) return describe("cant_start", f);
    // 2. The person stopped it. Not when the agent is open in another pane, which the failure row says: this panel would hide
    // that row, its Go there and Move here, and a message it says was not sent.
    if (runtime?.desired === "stopped" && failure?.code !== "open_in_other_pane") return describe("stopped", f);

    // 3–5. The account: no account, expired, or refused. A "not signed in" record (no turn was attempted, or srv found
    // no sign-in to use) is "no account yet" only when none is linked; a real turn's 401 is a refused sign-in.
    if (failure?.code === "auth") {
        const accountStatus = f.account?.status;
        if (accountStatus && ACCOUNT_SIGN_IN_NEEDED.has(accountStatus)) return describe("sign_in_expired", f);
        if (nothingRefused(failure) && !f.account?.linked) return describe("no_account", f);
        return describe("signed_out", f);
    }
    if (runtime?.state === "signed_out") {
        const accountStatus = f.account?.status;
        if (accountStatus && ACCOUNT_SIGN_IN_NEEDED.has(accountStatus)) return describe("sign_in_expired", f);
        return describe(f.account?.linked ? "signed_out" : "no_account", f);
    }

    // 6–8. The model route, then the plan's quota.
    if (failure?.code === "usage_limit" && failure.title === ROUTE_CREDITS_TITLE) return describe("route_credits", f);
    if (failure?.code === "route_refused") return describe("route_refused", f);
    if (failure?.code === "account_refused") return describe("account_refused", f);
    if (failure?.code === "usage_limit" && !(failure.resetsAtMs != null && failure.resetsAtMs <= f.now)) {
        return describe("out_of_quota", f);
    }
    if (runtime?.state === "limited") return describe("out_of_quota", f);

    // 9–12. Spend, the API, a revoked account, a move.
    if (f.spend) return describe("spend_cap", f);
    if (f.api.offline || f.api.degraded || f.api.retrying) return describe("api_offline", f);
    if (f.accountRemoved.length > 0) return describe("account_removed", f);
    if (f.moved) return describe("moved", f);

    // 13. Everything else has healed, but messages this pane holds are still queued (a rejected
    // or unconfirmed held send stays after the API returns). They must keep their controls.
    if ((f.heldHere ?? f.waiting) > 0) return describe("held_waiting", f);

    return null;
}

/** Whether a stored dismissal still applies to this descriptor. */
export function isDismissed(d: UnavailableDescriptor | null, dismissed: UnavailableFacts["dismissed"]): boolean {
    return !!d && d.dismissible && dismissed?.kind === d.dismissKey;
}

/** The panel's tier for a content width (the pane's layout width, pane zoom divided out). */
type PanelTier = "wide" | "medium" | "narrow" | "very-narrow";

/**
 * The width the pane's content is laid out in. CSS `zoom` scales the box it shows at, so the visual
 * width is `zoom` times the layout width the text actually gets (a 520 px pane at 200% is 260 px of
 * content). `--agent-pane-zoom` is the factor the pane publishes (agent-view-layout.tsx); a missing or
 * unusable one is 1.
 */
export function contentWidth(visualWidth: number, zoom: number): number {
    return Number.isFinite(zoom) && zoom > 0 ? visualWidth / zoom : visualWidth;
}

/**
 * The factor the panel's layout px are shown at: the product of the CSS `zoom` of the panel and every ancestor up to
 * the pane (each `undefined` or unusable one skipped). The pane's own zoom and the chrome zoom of the box the panel
 * sits in (`zoom: --zoomfactor / --agent-pane-zoom`) multiply to the chrome's, so a 400 px pane at 150% chrome zoom
 * lays the panel out at 267 px, not 400. When no element reports a zoom (a host with no computed `zoom`), `fallback`
 * (the pane's published `--agent-pane-zoom`) stands in.
 */
export function layoutZoom(zooms: Array<number | undefined>, fallback: number): number {
    const usable = zooms.filter((z): z is number => typeof z === "number" && Number.isFinite(z) && z > 0);
    return usable.length > 0 ? usable.reduce((a, b) => a * b, 1) : fallback;
}

export function panelTier(visualWidth: number): PanelTier {
    if (visualWidth >= 640) return "wide";
    if (visualWidth >= 360) return "medium";
    if (visualWidth >= 250) return "narrow";
    return "very-narrow";
}

/** The actions that stay on screen for a tier, and the rest that go behind "More". */
interface SplitActions {
    primary?: UnavailableActionId;
    inline: UnavailableActionId[];
    more: UnavailableActionId[];
}

export function splitActions(tier: PanelTier, d: UnavailableDescriptor): SplitActions {
    const secondaries = d.secondaries;
    if (tier === "wide") return { primary: d.primary, inline: secondaries, more: [] };
    // Medium: one secondary keeps its label (three labelled buttons and More don't fit 360 to 640 px with the longer
    // labels); the rest go behind More.
    if (tier === "medium") return { primary: d.primary, inline: secondaries.slice(0, 1), more: secondaries.slice(1) };
    // Narrow and very narrow: the primary stands alone, every secondary is behind More.
    return { primary: d.primary, inline: [], more: secondaries };
}

/** The panel is a blocking (error/warning) state, not an informational one. */
export function isBlockingKind(kind: UnavailableKind): boolean {
    return kind !== "none" && kind !== "account_removed" && kind !== "moved" && kind !== "held_waiting";
}
