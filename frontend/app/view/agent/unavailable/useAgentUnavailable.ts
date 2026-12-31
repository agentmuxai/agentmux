// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * useAgentUnavailable — the live facts behind the one "agent can't run" panel.
 *
 * It reads what the pane already keeps (the failure record and its verdict, srv's runtime row, the
 * account, the spend card, the API's reachability, a revoked account, the held messages), resolves
 * one descriptor through `agent-unavailable.ts`, and binds the descriptor's action ids to the real
 * commands. It also owns the 1500 ms entry debounce and the cross-window dismissal (block meta), so
 * the panel never flashes, never goes stale, and a dismissal holds in every window.
 *
 * Spec: docs/specs/SPEC_AGENT_UNAVAILABLE_PANEL_2026_12_12.md §4.
 */

import { createEffect, createMemo, createSignal, on, onCleanup, type Accessor } from "solid-js";
import { getBlockMetaKeyAtom, openLink } from "@/app/store/global";
import { mergeBlockEnv, setBlockMeta } from "@/app/store/block-meta";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { connectivity, loadConnectivity } from "@/app/store/connectivity";
import { turnFailure } from "../failure/refused-message";
import { restoreRefusedSend } from "../failure/refused-send-restore";
import { addEventListener as addPaneEventListener } from "@/app/store/agent-pane-state-store";
import { workingFromPhase } from "@/app/store/agent-pane-state/types";
import { onMuxEvent } from "@/app/store/mps";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { clearFailure } from "../failure/failure-writer";
import { openConnectors } from "@/app/store/section-panes";
import { openViewForPerson } from "@/app/deeplinks/open-view";
import { copyErrorReport } from "@/app/errors/CopyErrorButton";
import { formatErrorReport } from "@/app/errors/error-report";
import { t } from "@/app/i18n/i18n";
import { refusalWords } from "@/app/notification/action-failed";
import { useTick } from "@/app/hook/useTick";
import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import type { Account } from "@/app/view/identity/identity-model";
import { guideFor, type ProviderGuide } from "@/app/view/accounts/provider-guide";
import { isContainerAgentMode } from "@/util/runtime-kind";
import { resolveProviderAlias, type ProviderDefinition } from "../providers";
import { accountsCanAddAnother } from "../providers/add-another-account";
import { ENV_CONTENT_TYPE } from "../agent-env";
import { googleAccountKind } from "../failure/google-account-kind";
import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { waitsForKeyring } from "./keyring-wait";
import { cloudProjectEnv, isCloudProjectId, routeChosenByHand, withCloudProject } from "./cloud-project";
import type { LogFn } from "../../../agent-model/types";
import type { UseAgentControllerStatus } from "../hooks/useAgentControllerStatus";
import type { useOfflineInput } from "../offline/useOfflineInput";
import type { FailedTurnRecovery } from "../offline/failed-turn";
import type { SpendCard } from "../spend-stopped";
import { raisedCap, resetSpendToday, setSpendCap } from "../spend-stopped";
import { paneModelApiService, serviceReachability } from "../offline/offline-input";
import type { FailureVerdict } from "../failure/failure-verdict";
import {
    ACTION_LABEL_KEY,
    DESIRED_META_KEY,
    PANEL_DEBOUNCE_MS,
    UNAVAILABLE_DISMISSED_META_KEY,
    isAbsorbedFailure,
    isBlockingKind,
    isDismissed,
    rejectedKeyOf,
    resolveUnavailable,
    STARTER_QUOTA_TITLE,
    type AgentUnavailableView,
    type UnavailableAction,
    type UnavailableActionId,
    type UnavailableDescriptor,
    type UnavailableFacts,
    type UnavailableKind,
} from "./agent-unavailable";

/** The block meta that names the pane's API endpoint; `useOfflineInput` reads it too. */
const API_ENDPOINT_META_KEY = "agent:api_endpoint";

/** A label is cut for the sentence's and the button's width, with the full one in the tooltip. */
const LABEL_MAX = 28;

function cutLabel(label: string): string {
    return label.length > LABEL_MAX ? `${label.slice(0, LABEL_MAX - 1)}…` : label;
}

interface UseAgentUnavailableOptions {
    blockId: string;
    /** The agent definition's id (`agent.start` takes it). */
    agentId: string;
    provider: () => ProviderDefinition | undefined;
    providerId: () => string | undefined;
    paneModel: AgentPaneModel;
    block: () => { meta?: Record<string, unknown> } | undefined;
    /** The pane's controller status: the sign-in flow, and the two re-login paths. */
    status: Pick<UseAgentControllerStatus, "authUrl" | "flowRunning" | "relogin" | "loginViaTerminal">;
    /** Whether the launch says the provider is not signed in. */
    signedOut: () => boolean;
    /** The pane's account binding, extended with the current account and the switch candidates. */
    account: {
        currentAccount: () => Account | undefined;
        switchCandidates: () => Account[];
        /** The accounts "Use an existing account…" can adopt: the pane's bind candidates.
         *  Unlike switchCandidates these include the linked account while the agent is signed out,
         *  because adopting it is exactly what that action does. */
        bindCandidates: () => Account[];
        switchToAccount: (account: Account) => void;
        onBindAccount: (e?: MouseEvent) => void;
        onSwitchAccount: (e: MouseEvent) => void;
        signInAnother: () => void;
        /** The address the agent is signed in with, when it is known. */
        authEmail: () => string | undefined;
        /** Set when that address was typed by hand, so it says nothing about the kind of account. */
        address?: () => { value: string } | undefined;
    };
    offline: ReturnType<typeof useOfflineInput>;
    /** The pane's daily-cap card, when it is at the cap. */
    spendStopped: () => SpendCard | null;
    /** `useAgentFailure`'s verdict, so the panel and the failure row judge a cause the same way. */
    verdict: () => FailureVerdict | null;
    /** Re-run the turn that failed (the failure row's Retry). */
    retryLastTurn: () => void;
    /**
     * The pane's failed-turn recovery for a tracked network failure: Retry now goes through it —
     * busy-guarded, with the retry mark persisted before sending — and falls back to
     * `retryLastTurn` only when it has no turn to retry. Optional so callers without a recovery
     * (tests) keep the plain re-send.
     */
    recovery?: Pick<FailedTurnRecovery, "retry" | "retryBusy">;
    /** Stops the running turn (`Stop retrying`). */
    onStop: () => void;
    log: LogFn;
}

export interface UseAgentUnavailableResult {
    /** The panel to draw, or null when there is nothing to say (or it is dismissed or debouncing). */
    view: () => AgentUnavailableView | null;
    /** The state before the debounce and the dismissal: for suppressing the old surfaces at once. */
    rawKind: () => UnavailableKind;
    /** True while the panel owns the failure record (auth / usage_limit / route_refused). */
    absorbedRow: () => boolean;
    /** The rejected API key that stops this pane, dismissed panel or not. */
    rejectedKey: () => { name: string; service: string } | null;
    /** The agent's account is an API key: nothing about it is signed in again. */
    usesKey: () => boolean;
}

/**
 * The key may work again (the provider had a fault, or it was switched back on there): the refusal is taken off the pane,
 * stored and shown, so the next message goes. If the provider still refuses it, the panel comes back.
 */
async function tryKeyAgain(opts: UseAgentUnavailableOptions): Promise<void> {
    opts.log("auth", "Try again: the refused key's failure is cleared, the next message goes");
    try {
        await setBlockMeta(opts.blockId, { "agent:last_failure": null });
    } catch (e: unknown) {
        opts.log("auth", `the refusal could not be cleared: ${e instanceof Error ? e.message : String(e)}`);
        return;
    }
    clearFailure(opts.paneModel, { reason: "retried", onlyCode: "auth" });
}

/** Whether the in-app sign-in can add an account for this agent's provider. */
function canSignInAnotherFor(opts: UseAgentUnavailableOptions): boolean {
    // That sign-in is this computer's, which never reaches a container.
    return accountsCanAddAnother(opts.providerId()) && !isContainerAgentMode(opts.block()?.meta?.["agentMode"]);
}

/** The credentials-revoked notices the panel absorbs, cleared when a new sign-in starts. */
function useRevokedAccounts(opts: UseAgentUnavailableOptions): Accessor<string[]> {
    const [revoked, setRevoked] = createSignal<string[]>([]);
    const unsub = onMuxEvent(`agentcredentials:revoked:${opts.agentId}`, ({ provider }: { provider?: string }) => {
        setRevoked((prev) => (provider && !prev.includes(provider) ? [...prev, provider] : prev));
    });
    onCleanup(unsub);
    createEffect(
        on(
            () => opts.status.authUrl(),
            (url, was) => {
                if (url && !was) setRevoked([]);
            },
            { defer: true }
        )
    );
    return revoked;
}

/**
 * The account move srv wrote on this pane (`switch.rs`), while it is still news after a failover. srv clears it on
 * the first turn the pane completes on the new account, so its presence is the whole test: a move the agent has
 * lived through is already gone from the meta, whether or not a pane was open to see that turn end.
 */
function moveFact(meta: Record<string, unknown> | undefined): UnavailableFacts["moved"] {
    const m = meta?.["agent:account_move"] as
        | { from: string; from_label: string; to: string; to_label: string; at: number; by: string }
        | undefined;
    if (!m || (m.by !== "failover" && m.by !== "failover:expired")) return null;
    return { to: m.to_label, from: m.from_label || undefined, fromId: m.from };
}

/** Every fact the panel reads, gathered once per reactive read. */
function readFacts(args: {
    opts: UseAgentUnavailableOptions;
    now: number;
    dismissed: UnavailableFacts["dismissed"];
    revoked: string[];
}): UnavailableFacts {
    const { opts, dismissed, revoked } = args;
    const meta = opts.block()?.meta;
    const runtime = sharedAgentRuntime().rowOfBlock(opts.blockId);
    const failure = turnFailure(opts.paneModel.state.failure);
    const data = failure?.data;
    const account = opts.account.currentAccount();
    const spend = opts.spendStopped();
    const retry = opts.offline.apiRetry();
    const api = serviceReachability(
        connectivity()?.services,
        paneModelApiService(opts.provider()?.supportedVendors, getBlockMetaKeyAtom(opts.blockId, API_ENDPOINT_META_KEY)())
    );
    const phase = opts.paneModel.state.turnPhase;
    return {
        now: args.now,
        keyringLocked: waitsForKeyring(opts.blockId),
        provider: opts.provider()?.displayName ?? "the model",
        failure: data
            ? {
                  code: data.code,
                  title: data.title,
                  detail: data.detail,
                  stderrTail: data.stderrTail,
                  resetsAtMs: data.resetsAtMs,
                  limitWindow: data.limitWindow,
                  turnAttempted: failure!.turnAttempted !== false,
                  at: failure!.at,
              }
            : null,
        verdict: data ? opts.verdict() : null,
        // `stopped` is the person's explicit stop, which the block records; srv derives a wanted
        // state from the runtime state too, and an errored agent is not "stopped".
        runtime: runtime
            ? {
                  state: runtime.state,
                  desired: opts.block()?.meta?.[DESIRED_META_KEY] as string | undefined,
                  blocked: runtime.blocked,
                  resetsAt: runtime.resets_at,
              }
            : { desired: opts.block()?.meta?.[DESIRED_META_KEY] as string | undefined },
        account: account ? { linked: true, label: account.display_name || account.name, status: account.status, keyService: account.kind === "api_key" ? account.provider : undefined } : { linked: false },
        signedOut: opts.signedOut(),
        candidates: opts.account.switchCandidates().map((a) => ({ id: a.id, label: a.display_name || a.name })),
        bindCandidates: opts.account.bindCandidates().map((a) => ({ id: a.id, label: a.display_name || a.name })),
        canAddAccount: canSignInAnotherFor(opts),
        spend: spend ? { at: spend.at, scope: spend.scope, spent: spend.spent, cap: spend.cap, route: spend.place || spend.route, routeId: spend.route } : null,
        api: {
            offline: api === "offline",
            degraded: api === "degraded",
            retrying: retry !== null,
            retryBusy:
                retry !== null &&
                (retry.errorStatus === 429 ||
                    retry.errorStatus === 529 ||
                    retry.error === "rate_limit" ||
                    retry.error === "overloaded_error"),
            retryInMs: retry ? Math.max(0, retry.nextRetryAt - Math.max(args.now, Date.now())) : undefined,
        },
        accountRemoved: revoked,
        moved: moveFact(meta),
        waiting: opts.offline.held().length + (runtime?.held_for_you ?? 0),
        heldHere: opts.offline.held().length,
        disconnected: phase.kind === "Disconnected",
        signInFlowRunning: !!opts.status.authUrl(),
        dismissed,
        // Not for a harness that signs in from its Shell drawer: there the person opens the link themselves.
        containerOrHeadless: isContainerAgentMode(opts.block()?.meta?.["agentMode"]) && !opts.provider()?.containerShellSignIn,
        containerClaude: isContainerAgentMode(opts.block()?.meta?.["agentMode"]) && !!opts.provider()?.containerShellSignIn,
        // srv names a used-up quota of a Workspace account by its title (it reads the machine's own sign-in too); a linked account's address
        // says it otherwise. An agent on a key or a Google Cloud project is on that route's quota, whatever account is linked.
        workspaceAccount:
            opts.providerId() === "agy" &&
            !routeChosenByHand(meta?.["cmd:env"]) &&
            (data?.title === STARTER_QUOTA_TITLE || googleAccountKind(opts.account.address?.()?.value ? undefined : opts.account.authEmail()) === "workspace"),
        turnRunning: workingFromPhase(phase) || (opts.offline.releasing?.() ?? false),
        heldAutoReleases: opts.offline.willAutoRelease(),
    };
}

/** A usage limit heals at its reset, not up to a minute later: a timer for the nearest one. */
function useResetTimer(facts: Accessor<UnavailableFacts>, bump: () => void): void {
    createEffect(() => {
        const at = facts().failure?.resetsAtMs ?? facts().runtime?.resetsAt;
        if (typeof at !== "number" || !Number.isFinite(at)) return;
        const delay = at - Date.now();
        if (delay <= 0 || delay > 24 * 60 * 60_000) return;
        const timer = setTimeout(bump, delay + 1_000);
        onCleanup(() => clearTimeout(timer));
    });
}

/** While a busy-retry panel is on screen, refresh its countdown about every 5 s; idle when not shown. */
function useBusyRetryTimer(active: Accessor<boolean>, bump: () => void): void {
    createEffect(() => {
        if (!active()) return;
        const timer = setInterval(bump, 5_000);
        onCleanup(() => clearInterval(timer));
    });
}

/**
 * Entry debounce: a blocking state must hold PANEL_DEBOUNCE_MS; informational states show at once, and
 * every exit is immediate. The timer lives outside the effect, so a facts change that does not change
 * the kind (srv's row, the verdict, a tick) cannot cancel it and leave the panel unarmed.
 */
function useEntryDebounce(descriptor: Accessor<UnavailableDescriptor | null>): Accessor<boolean> {
    const [armed, setArmed] = createSignal(false);
    let armedKind: string | null = null;
    let disarmTimer: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => clearTimeout(disarmTimer));
    createEffect(() => {
        const d = descriptor();
        if (!d) {
            armedKind = null;
            clearTimeout(disarmTimer);
            disarmTimer = undefined;
            setArmed(false);
            return;
        }
        if (!isBlockingKind(d.kind)) {
            armedKind = d.kind;
            clearTimeout(disarmTimer);
            disarmTimer = undefined;
            setArmed(true);
            return;
        }
        if (armedKind === d.kind) return;
        armedKind = d.kind;
        clearTimeout(disarmTimer);
        setArmed(false);
        disarmTimer = setTimeout(() => {
            disarmTimer = undefined;
            setArmed(true);
        }, PANEL_DEBOUNCE_MS);
    });
    return armed;
}

/** A dismissal covers one episode: the next completed turn, or the state healing, clears it (§4.4). */
function clearDismissal(opts: UseAgentUnavailableOptions, dismissed: Accessor<UnavailableFacts["dismissed"]>): void {
    if (!dismissed()) return;
    void setBlockMeta(opts.blockId, { [UNAVAILABLE_DISMISSED_META_KEY]: null }).catch(() => {});
}

/**
 * The pane's own completion and heal events, which end a dismissal's episode. A completed turn also ends a move
 * notice, but srv owns that (`switch::clear_move_after_turn`), so it lands even when no pane was open to see the turn
 * end; the panel just reads the move while it is there.
 */
function registerDismissalLifecycle(
    opts: UseAgentUnavailableOptions,
    dismissed: Accessor<UnavailableFacts["dismissed"]>,
    rawKind: Accessor<UnavailableKind>
): void {
    onCleanup(
        addPaneEventListener((blockId, event) => {
            if (blockId !== opts.blockId || event.type !== "turn-ended" || event.outcome !== "completed") return;
            clearDismissal(opts, dismissed);
        })
    );
    // Only a transition away from a state clears it on heal: a pane that has not read its facts yet
    // must not wipe the dismissal another window wrote (it holds in every window, §4.5).
    createEffect(
        on(
            rawKind,
            (kind, was) => {
                if (kind === "none" && was && was !== "none") clearDismissal(opts, dismissed);
            },
            { defer: true }
        )
    );
}

/** What the panel's actions run: the hook's commands, in one bag. */
interface UnavailableActs {
    dismissedWrite: (d: UnavailableDescriptor) => void;
    startAgent: () => void;
    copyDetails: (d: UnavailableDescriptor) => void;
    upgradePlan: () => void;
    toggleDetails: () => void;
    setRefused: (message: string | undefined) => void;
    /** The account a failover moved away from, while the move is still news. */
    movedFromId: () => string | undefined;
    /** Opens the Google Cloud project form under the sentence. */
    openCloudProject: () => void;
}

/** srv's refusal reason, in the words the panel can show. */
function reasonOf(e: unknown): string {
    return refusalWords(e instanceof Error ? e.message : String(e));
}

function writeDismissal(opts: UseAgentUnavailableOptions, d: UnavailableDescriptor): void {
    void setBlockMeta(opts.blockId, {
        [UNAVAILABLE_DISMISSED_META_KEY]: { kind: d.dismissKey, at: Date.now() },
    });
}

async function startAgent(
    opts: UseAgentUnavailableOptions,
    busy: Accessor<boolean>,
    setBusy: (value: boolean) => void,
    setRefused: (value: string | undefined) => void
): Promise<void> {
    if (busy() || !opts.agentId) return;
    setBusy(true);
    setRefused(undefined);
    try {
        await RpcApi.AgentStartCommand(TabRpcClient, { agent_id: opts.agentId, block_id: opts.blockId });
    } catch (e) {
        setRefused(reasonOf(e));
    } finally {
        setBusy(false);
    }
}

/**
 * Antigravity's business route: the agent's environment gets the Google Cloud project (`withCloudProject`), and the agent starts
 * again, since an environment is read at a launch. The form closes once both are done; a refusal at either step is said under it.
 */
async function useCloudProject(
    opts: UseAgentUnavailableOptions,
    project: string,
    state: { setBusy: (value: boolean) => void; setOpen: (value: boolean) => void; setRefused: (value: string | undefined) => void }
): Promise<void> {
    if (!opts.agentId) return;
    if (!isCloudProjectId(project)) {
        state.setRefused(t("unavailable.cloud.invalid"));
        return;
    }
    state.setBusy(true);
    state.setRefused(undefined);
    try {
        const stored = await RpcApi.GetAgentContentCommand(TabRpcClient, { agent_id: opts.agentId, content_type: ENV_CONTENT_TYPE });
        await RpcApi.SetAgentContentCommand(TabRpcClient, {
            agent_id: opts.agentId,
            content_type: ENV_CONTENT_TYPE,
            content: withCloudProject(stored?.content, project),
        });
        // The pane restarts on its own launch environment (`cmd:env`), not on the definition: it gets the lines as well.
        await mergeBlockEnv(opts.blockId, cloudProjectEnv(project));
        opts.log("auth", "Google Cloud project saved to the agent's environment — starting the agent again");
        await RpcApi.AgentStopCommand(TabRpcClient, { blockid: opts.blockId, force: false });
        await RpcApi.AgentStartCommand(TabRpcClient, { agent_id: opts.agentId });
        state.setOpen(false);
    } catch (e) {
        state.setRefused(t("unavailable.cloud.saveFailed", { reason: reasonOf(e) }));
    } finally {
        state.setBusy(false);
    }
}

function copyUnavailableDetails(
    opts: UseAgentUnavailableOptions,
    d: UnavailableDescriptor,
    setCopyState: (value: "idle" | "copied" | "failed") => void,
    setTimer: (timer: ReturnType<typeof setTimeout> | undefined) => void
): void {
    const report = formatErrorReport({
        title: d.title,
        message: [d.sentence, d.sentenceSuffix].filter(Boolean).join(" "),
        code: d.codeLine,
        where: `Agent unavailable · pane ${opts.blockId.slice(0, 8)}`,
        details: [d.rawDetail, d.stderrTail].filter(Boolean).join("\n\n") || undefined,
    });
    void copyErrorReport(report).then((ok) => {
        setCopyState(ok ? "copied" : "failed");
        setTimer(setTimeout(() => setCopyState("idle"), 2000));
    });
}

function upgradePlan(opts: UseAgentUnavailableOptions): void {
    const brand = resolveProviderAlias(opts.providerId() ?? "") as ProviderGuide["brand"];
    const link = guideFor(brand)?.pointers.find((p) => /plan|pricing|upgrade/i.test(p.label));
    if (link) openLink(link.url.value);
    else void openConnectors("accounts");
}

/** Whether a turn ran before the failure the panel is showing: what a login may retry afterwards. */
function attemptedTurn(opts: UseAgentUnavailableOptions): boolean {
    const failure = turnFailure(opts.paneModel.state.failure);
    return failure != null && failure.turnAttempted !== false && opts.verdict() === "active";
}

/** "Switch to …": the candidate the descriptor names moves the agent over. */
function switchToCandidate(opts: UseAgentUnavailableOptions, d: UnavailableDescriptor): void {
    const target = opts.account.switchCandidates().find((a) => a.id === d.switchToId || (a.display_name || a.name) === d.switchTo);
    if (target) opts.account.switchToAccount(target);
}

/**
 * "Retry now": a failed turn goes again; a connectivity-only offline state has no turn to re-send,
 * so it lifts the hold and lets what waits go out (never an answered message). A tracked failed
 * turn is retried through the recovery, as the failure row's Retry does (`useAgentFailure.doRetry`):
 * a retry already in flight sends nothing more, and the recovery persists its mark before sending.
 * Only a turn it does not track falls back to the plain re-send.
 */
function retryNow(opts: UseAgentUnavailableOptions, d: UnavailableDescriptor): void {
    const failure = turnFailure(opts.paneModel.state.failure);
    if (d.kind === "api_offline" && (failure == null || failure.turnAttempted === false)) {
        void opts.offline.sendNow();
        return;
    }
    if (opts.recovery?.retryBusy()) return;
    if (!opts.recovery?.retry()) opts.retryLastTurn();
}

/** What each action id does; the one switch every panel button goes through. */
function actOn(
    acts: UnavailableActs,
    opts: UseAgentUnavailableOptions,
    d: UnavailableDescriptor,
    id: UnavailableActionId,
    e?: MouseEvent
): void {
    switch (id) {
        case "unlock_keyring":
            // The system's own dialog. The pane starts on its own once the keyring is open.
            void unlockMuxBusKeyring().catch((err) => acts.setRefused(reasonOf(err)));
            return;
        case "start":
        case "try_again":
            acts.startAgent();
            return;
        case "try_key":
            void tryKeyAgain(opts);
            return;
        case "sign_in":
        case "sign_in_again":
        case "sign_in_claude":
            opts.log("auth", "Sign in — starting the provider login");
            // The flag says whether a turn ran before this failure (a pre-launch login must not resend
            // an old message), and the click is the anchor a harness's own sign-in picker opens at.
            void opts.status.relogin({ retryAfterLogin: attemptedTurn(opts), event: e });
            return;
        case "sign_in_terminal":
            opts.log("auth", "Sign in with terminal — opening a console window for browser login");
            void opts.status.loginViaTerminal({ retryAfterLogin: attemptedTurn(opts) });
            return;
        case "use_account":
            opts.account.onBindAccount(e);
            return;
        case "switch_to":
            switchToCandidate(opts, d);
            return;
        case "switch_account":
            if (e) opts.account.onSwitchAccount(e);
            return;
        case "add_account":
            opts.account.signInAnother();
            return;
        case "use_cloud_project":
            acts.openCloudProject();
            return;
        case "open_accounts":
            void openConnectors("accounts");
            return;
        case "upgrade_plan":
            acts.upgradePlan();
            return;
        case "open_settings":
            void openViewForPerson("settings");
            return;
        case "raise_cap": {
            const spend = opts.spendStopped();
            if (spend) {
                // srv's refusal reason is shown under the buttons, as the deleted spend card showed it.
                acts.setRefused(undefined);
                void setSpendCap(opts.blockId, raisedCap(spend.cap)).catch((e) => acts.setRefused(reasonOf(e)));
            }
            return;
        }
        case "reset_spend":
            acts.setRefused(undefined);
            void resetSpendToday(opts.blockId).catch((e) => acts.setRefused(reasonOf(e)));
            return;
        case "retry_now":
            retryNow(opts, d);
            return;
        case "stop_retrying":
            opts.onStop();
            return;
        case "send_now":
            void opts.offline.sendNow();
            return;
        case "copy_details":
            acts.copyDetails(d);
            return;
        case "details":
            acts.toggleDetails();
            return;
        case "dismiss":
            acts.dismissedWrite(d);
            return;
        case "undo": {
            // Undo goes back to the account the failover left, when it is still a switch candidate;
            // otherwise the first candidate is the nearest way back.
            const from = acts.movedFromId();
            const candidates = opts.account.switchCandidates();
            const previous = (from ? candidates.find((a) => a.id === from) : undefined) ?? candidates[0];
            if (previous) opts.account.switchToAccount(previous);
            else void openConnectors("accounts");
            return;
        }
        case "open_my_agents":
            void openViewForPerson("swarm");
            return;
    }
}

function labelFor(d: UnavailableDescriptor, id: UnavailableActionId): { label: string; title?: string } {
    if ((id === "sign_in" || id === "sign_in_again") && d.sentenceSuffix) {
        return { label: t(ACTION_LABEL_KEY.sign_in) };
    }
    if (id === "switch_to") {
        const full = d.switchTo ?? "";
        return { label: t(ACTION_LABEL_KEY.switch_to, { name: cutLabel(full) }), title: full || undefined };
    }
    return { label: t(ACTION_LABEL_KEY[id]) };
}

/** The drawable view of one descriptor: its buttons, labels and clicks, and the pane's held input. */
function buildView(
    opts: UseAgentUnavailableOptions,
    d: UnavailableDescriptor,
    state: {
        startBusy: Accessor<boolean>;
        expanded: Accessor<boolean>;
        copyState: Accessor<AgentUnavailableView["copyState"]>;
        refused: Accessor<string | undefined>;
        cloud: { open: Accessor<boolean>; busy: Accessor<boolean>; submit: (project: string) => void; cancel: () => void };
        turnRunning: boolean;
    },
    acts: UnavailableActs
): AgentUnavailableView {
    const ids: UnavailableActionId[] = [...(d.primary ? [d.primary] : []), ...d.secondaries];
    const actions: UnavailableAction[] = ids.map((id) => {
        const { label, title } = labelFor(d, id);
        return {
            id,
            label,
            title,
            ...(id === "dismiss" ? { close: true } : {}),
            ...(id === "unlock_keyring" ? { operatorOnly: "Only the person at this computer unlocks the keyring." } : {}),
            ...(id === d.primary && (id === "start" || id === "try_again") ? { disabled: state.startBusy() } : {}),
            onClick: (e?: MouseEvent) => actOn(acts, opts, d, id, e),
        };
    });
    return {
        descriptor: d,
        actions,
        ...(d.primary ? { primary: actions[0] } : {}),
        held: opts.offline.held(),
        waiting: d.waiting,
        expanded: state.expanded(),
        copyState: state.copyState(),
        refused: state.refused(),
        startBusy: state.startBusy(),
        ...(ids.includes("use_cloud_project")
            ? { cloudProject: { open: state.cloud.open(), busy: state.cloud.busy(), onSubmit: state.cloud.submit, onCancel: state.cloud.cancel } }
            : {}),
        ...(state.turnRunning && d.kind === "held_waiting" ? {} : { onSendNow: () => void opts.offline.sendNow() }),
        onCancelHeld: (id: string) => opts.offline.cancel(id),
        onDismiss: () => acts.dismissedWrite(d),
    };
}

export function useAgentUnavailable(opts: UseAgentUnavailableOptions): UseAgentUnavailableResult {
    // `useTick` is a counter, not a clock: read it so `now` follows it, then ask the clock itself.
    const tick = useTick(60_000);
    const [resetTick, setResetTick] = createSignal(0);
    const now = createMemo(() => {
        tick();
        resetTick();
        return Date.now();
    });
    if (connectivity() === null) void loadConnectivity();

    const [expanded, setExpanded] = createSignal(false);
    const [copyState, setCopyState] = createSignal<"idle" | "copied" | "failed">("idle");
    const [refused, setRefused] = createSignal<string | undefined>(undefined);
    const [startBusy, setStartBusy] = createSignal(false);
    const [cloudOpen, setCloudOpen] = createSignal(false);
    const [cloudBusy, setCloudBusy] = createSignal(false);
    let copyTimer: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => clearTimeout(copyTimer));

    const revoked = useRevokedAccounts(opts);
    const dismissed = () =>
        getBlockMetaKeyAtom(opts.blockId, UNAVAILABLE_DISMISSED_META_KEY)() as { kind?: string; at?: number } | undefined;

    const facts = createMemo<UnavailableFacts>(() =>
        readFacts({
            opts,
            now: now(),
            dismissed: dismissed(),
            revoked: revoked(),
        })
    );
    // Messages held for the API are only visible and cancellable here (the old held zone is gone), so
    // they are neither dismissed nor held back by the entry debounce: the panel is the way back to them.
    const heldWaiting = () => opts.offline.held().length > 0;
    const descriptor = createMemo<UnavailableDescriptor | null>(() => {
        const d = resolveUnavailable(facts());
        return isDismissed(d, dismissed()) && !heldWaiting() ? null : d;
    });

    useResetTimer(facts, () => setResetTick((n) => n + 1));
    const armed = useEntryDebounce(descriptor);
    const busyCountdownActive = createMemo(
        () => armed() && descriptor()?.kind === "api_offline" && !facts().api.offline && !!facts().api.retryBusy
    );
    useBusyRetryTimer(busyCountdownActive, () => setResetTick((n) => n + 1));
    const rawKind = createMemo<UnavailableKind>(() => resolveUnavailable(facts())?.kind ?? "none");
    registerDismissalLifecycle(opts, dismissed, rawKind);

    const absorbedRow = () => {
        const failure = opts.paneModel.state.failure;
        return !!failure?.data && isAbsorbedFailure(failure.data.code);
    };

    const acts: UnavailableActs = {
        // The panel stands in for the failure row, so with it gone nothing offers a refused message: it goes back
        // to the composer, as the row's own Dismiss does. A row the panel does not stand in for shows again and can
        // still send it, so the message stays kept.
        dismissedWrite: (d) => {
            writeDismissal(opts, d);
            if (!opts.paneModel.state.failure || absorbedRow()) void restoreRefusedSend(opts.blockId);
        },
        startAgent: () => void startAgent(opts, startBusy, setStartBusy, setRefused),
        copyDetails: (d) => {
            clearTimeout(copyTimer);
            copyUnavailableDetails(opts, d, setCopyState, (timer) => (copyTimer = timer));
        },
        upgradePlan: () => upgradePlan(opts),
        toggleDetails: () => setExpanded((was) => !was),
        setRefused: (message) => setRefused(message),
        movedFromId: () => facts().moved?.fromId,
        openCloudProject: () => {
            setRefused(undefined);
            setCloudOpen(true);
        },
    };
    const cloud = {
        open: cloudOpen,
        busy: cloudBusy,
        submit: (project: string) => void useCloudProject(opts, project, { setBusy: setCloudBusy, setOpen: setCloudOpen, setRefused }),
        cancel: () => {
            setRefused(undefined);
            setCloudOpen(false);
        },
    };

    const view = createMemo<AgentUnavailableView | null>(() => {
        const d = descriptor();
        if (!d) return null;
        if (!armed() && !heldWaiting()) return null;
        return buildView(opts, d, { startBusy, expanded, copyState, refused, cloud, turnRunning: !!facts().turnRunning }, acts);
    });

    const rejectedKey = createMemo(() => rejectedKeyOf(facts()), null, { equals: (a, b) => a?.name === b?.name && a?.service === b?.service });
    const usesKey = createMemo(() => !!facts().account?.keyService);
    return { view, rawKind, absorbedRow, rejectedKey, usesKey };
}
