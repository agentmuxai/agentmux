// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * useAgentControllerStatus — runs an agent pane's launch and login flows.
 *
 * Step 4 of docs/specs/SPEC_AGENT_VIEW_MODULARIZATION_2026_04_13.md.
 *
 * Every piece of state here (the footer phase, `canRetry`, `authStatus`,
 * the auth URL and notice, `loginWaiting`, the in-flight login, the cancel
 * flag and the recovery intent) lives in one per-pane reducer,
 * `store/launch-phase-state`. This hook does the I/O and reports each step
 * to it as a command. The provider steps (resolve the CLI, check auth, log
 * in and confirm, restart the controller) come from
 * flows/login-and-confirm.ts, shared with the mount-time launch flow and
 * `/login`.
 *
 * Functions exposed:
 *   - startLaunchFlow() — runs the mount-time launch flow once
 *   - relogin() / loginViaTerminal() — the pane's login actions
 *   - cancelLogin() — cancels the login in flight and kills the host CLI
 *
 * `setAuthUrl` is exposed alongside the accessor because the slash-command
 * `/login` handler in agent-view.tsx needs to manually set the OAuth URL
 * when the user types the command directly (separate from the launch
 * flow's auto-login phase).
 */

import { refusedSendOf } from "../failure/refused-send";
import { srvHoldBeforeRestart } from "../offline/own-send";
import { createMemo, onCleanup, type Accessor } from "solid-js";
import { withLoginWindow } from "../flows/login-window";
import { takeSignInRequest } from "../flows/sign-in-request";
import { loginBackend } from "../flows/login-backend";
import { newLoginId, paneLoginId } from "../flows/login-owner";
import { getBlockMetaKeyAtom } from "@/app/store/global";
import { sleep } from "@/util/util";
import { RpcApi } from "@/app/store/rpc-api";
import * as MOS from "@/app/store/mos";
import { TabRpcClient } from "@/app/store/rpc-util";
import { boundAccountDir, prestartContainerAgent, runLaunchFlow } from "../flows/launch-flow";
import { hostSignInCannotReach, shellSignInCommand, signInInShell } from "../flows/shell-sign-in";
import { signInToContainer } from "../flows/container-sign-in";
import { setGoodNotice } from "../flows/good-notice";
import {
    checkCliAuth,
    logInAndConfirm,
    resolveProviderCli,
    type LoginConfirmation,
} from "../flows/login-and-confirm";
import { geminiCheckEnv } from "../flows/gemini-sign-in";
import { registerController } from "../flows/register-controller";
import { createKeyringGate, waitsForKeyring } from "../unavailable/keyring-wait";
import { accountToReconnect } from "../flows/shared-account-relogin";
import type { LaunchPhase } from "../../../agent-model/launch-phase";
import type { LoginChoice, ProviderDefinition } from "../providers";
import { usesOwnModelServer } from "../providers/vendor-env";
import { choiceTarget } from "../flows/login-choice";
import { setLoginSubject, subjectOfChoice } from "../flows/login-subject";
import { ContextMenuModel } from "@/app/store/contextmenu";
import { t } from "@/app/i18n/i18n";
import { notifyLinksChanged } from "@/app/view/identity/account-agents";
import type { Account } from "@/app/view/identity/identity-model";
import {
    createLaunchPhaseStore,
    type AuthStatus,
    type LaunchPhaseStore,
    type LoginVia,
    type MountResult,
} from "@/app/store/launch-phase-state";
import type { LoginStep } from "@/app/store/launch-phase-state/types";
import { isRemotePane } from "@/app/store/remote-pane-guard";

import type { LogFn } from "../../../agent-model/types";
import { ensureProviderAuthDir } from "../agent-launch-env";
import { markAgentOpen } from "../open-trace";
import type { BlockControllerRuntimeStatus } from "@/types/rpc/BlockControllerRuntimeStatus";
import { isContainerAgentMode } from "@/util/runtime-kind";
export type { LogFn };

export interface UseAgentControllerStatusOptions {
    blockId: string;
    provider: Accessor<ProviderDefinition | undefined>;
    log: LogFn;
    onLoginSuccess?: (email: string | null, unconfirmed?: boolean) => void;
    /** A sign-in succeeded and no other recovery is running: the pane's refused sign-in is answered, before the restart. */
    onRefusalAnswered?: () => void;
    /** Forwarded to the launch flow — see `LaunchFlowOptions.onNotify`. */
    onNotify?: (text: string, style: "info" | "warning", kind?: "sign-in") => void;
    /** An account was bound to this agent (`bindExistingAccount`) and the move is in effect or will
     *  be: `label` names it. The transcript's "sign in" line is answered here, as a login answers it
     *  through `onLoginSuccess`. */
    onAccountBound?: (label: string) => void;
    /** Called once when the launch flow completes successfully and the agent is ready to receive messages. */
    onReady?: () => void;
    /**
     * Called when a recovery action (relogin / terminal login) has
     * successfully refreshed the credential. The pane wires this to retry the
     * failed turn, so a single recovery click both fixes the credential AND
     * drives the agent back to a working state — without it, the login
     * succeeds silently and the 401 failure row lingers (the "Login Again does
     * nothing" symptom).
     */
    onRecovered?: (srvRunsIt?: boolean) => void;
    /** A sign-in made here, before any turn, with a message held while signed out: it is to be sent now. */
    onSignedInUnsent?: () => void;
    /** A sign-in that leaves nothing for the pane to resend: its signed-out state is over. */
    onSignedInIdle?: () => void;
    /**
     * Returns the pane's current `{rows, cols}` (or undefined if not laid out
     * yet). Forwarded to the launch flow to seed the PTY size at spawn.
     */
    getInitialTermSize?: () => { rows: number; cols: number } | undefined;
    /** Forwarded to the launch flow — see `LaunchFlowOptions.onControllerStatus`. */
    onControllerStatus?: (rts: BlockControllerRuntimeStatus) => void;
}

/** `relogin`'s options. `event`: the click that asked, which a harness with several sign-ins (Pi) opens its menu at; `choice`: the pick. */
export interface ReloginOpts {
    retryAfterLogin?: boolean;
    event?: MouseEvent;
    choice?: LoginChoice;
}

export interface UseAgentControllerStatus {
    authUrl: Accessor<string | null>;
    setAuthUrl: (url: string | null) => void;
    /**
     * User-visible auth-recovery notice, rendered as an error box above the
     * composer (same surface as the auth-URL box). Set when a recovery action
     * fails in a way the user must react to — e.g. "Login Again" captured no
     * OAuth URL so nothing opened (retro-agent-auth-relogin-noop-2026-07-01
     * §5.1: never fail silently). Cleared on the next recovery attempt.
     */
    authNotice: Accessor<string | null>;
    setAuthNotice: (notice: string | null) => void;
    canRetry: Accessor<boolean>;
    flowRunning: Accessor<boolean>;
    agentReady: Accessor<boolean>;
    isLoading: Accessor<boolean>;
    loginWaiting: Accessor<boolean>;
    /** The pane's own sign-in is under way and nothing has signed the agent in yet. */
    signInPending: Accessor<boolean>;
    /** End that sign-in: the agent turned out to be signed in from outside it. */
    endSignInDoneElsewhere: () => void;
    /** What the flow is doing right now, for a specific footer label instead
     *  of a generic "Working…" — see launch-phase.ts. */
    launchPhase: Accessor<LaunchPhase | null>;
    /** Durable logged-in/logged-out state for the composer strip's status
     *  tag — see the `AuthStatus` doc comment above. */
    authStatus: Accessor<AuthStatus>;
    startLaunchFlow: () => Promise<void>;
    /**
     * Force a provider re-login, bypassing the auth-status check. Wired to
     * TWO different call sites with different retry semantics:
     *   - The failure-banner "Login Again" action (a real turn failed on a
     *     401): `retryAfterLogin` defaults to true so the failed turn
     *     resends automatically once the credential is fixed.
     *   - The mount-time "Log in" button (agent-view.tsx, shown on
     *     `canRetry`/auth_failed — no turn was ever attempted): callers MUST
     *     pass `{ retryAfterLogin: false }`, or a successful login on an
     *     agent with prior history silently resends its LAST OLD MESSAGE as
     *     a brand-new turn the instant login completes — surprising on its
     *     own, and it also buries the "Login successful" notification under
     *     the new turn's immediate stream of output (reported: "no
     *     indication" after a successful mount-time login).
     * Always opens the OAuth, bypassing CheckCliAuth. See
     * SPEC_REAUTH_FROM_AUTH_ERROR §11.
     */
    relogin: (opts?: ReloginOpts) => Promise<void>;
    /**
     * Open a real terminal window (CREATE_NEW_CONSOLE on Windows) running the
     * provider's login command so the OS can open the browser — the piped/PTY
     * paths that `runCliLogin` uses are headless and block the browser. After
     * spawning, polls every 5s for up to 5 minutes; once credentials appear,
     * seeds a real per-account isolated dir and registers/links the account
     * (not just a file — PLAN_LOGIN_SINGLE_PATH_CONSOLIDATION_2026_07_20.md §7).
     */
    /**
     * Open a real terminal for the browser OAuth.
     *
     * `retryAfterLogin` mirrors {@link relogin}'s identical argument and must
     * be decided by the CALLER, at click time, from the failure the button
     * belongs to — NOT re-derived after the fact. Defaults to `true` (a turn
     * ran and failed on auth; re-run it). Pass `false` for the pre-launch
     * case: no turn ever ran, so there is nothing to retry and the agent needs
     * its startup sequence instead.
     *
     * Deriving this after login succeeded is what produced the cross-hook race
     * reagent and manoz both caught on PR #2951 — the success path's own
     * `setCanRetry(false)` synchronously flushes an effect that clears the
     * failure this decision was being read from.
     */
    loginViaTerminal: (opts?: { retryAfterLogin?: boolean }) => Promise<void>;
    /**
     * AuthUrlBox's "Use terminal instead" secondary action
     * (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.3 surface 2): cancels
     * whichever in-app login session is currently in flight and switches to
     * loginViaTerminal() once it's actually torn down (loginViaTerminal()
     * alone would no-op — it guards on the same in-flight flag).
     */
    useTerminalInstead: () => Promise<void>;
    /**
     * An API key was saved or chosen for this agent in the login panel: ends the in-app login in flight, waits for it
     * to tear down (starting the launch flow at once would clear its cancel and leave it polling), then starts the
     * agent, which takes the key from the account now linked to it.
     */
    startAfterKey: () => Promise<void>;
    cancelLogin: () => void;
    /**
     * True once `cancelLogin()` has fired for the CURRENTLY in-flight login
     * attempt (any of relogin()/loginViaTerminal(), OR
     * /login via `resetCancelled()` below — reset false at the start of
     * each). Exposed so a caller with its own long-running poll against the
     * SAME shared AuthUrlBox UI — /login (commands/global/login.ts) is the
     * one case, since it drives the identical `setAuthUrl`/Cancel/"Use
     * terminal instead" surface but isn't itself one of the functions
     * above — can notice an explicit cancel and stop polling instead of
     * running to its own multi-minute timeout. reagent P1 on PR #2413
     * (round 3, second pass).
     */
    isCancelled: () => boolean;
    /**
     * Reset the cancellation flag `isCancelled()` reads, mirroring the
     * reset every OTHER login-starting function
     * (relogin()/loginViaTerminal()) already does at its
     * own start. /login (commands/global/login.ts) is the one login-
     * starting flow that lives outside this hook and never called any of
     * those three, so without this a PRIOR attempt's cancel (via the same
     * shared AuthUrlBox's Cancel button) left `isCancelled()` reading
     * `true` forever — every SUBSEQUENT, otherwise-unrelated /login
     * invocation in the pane then hit its cancellation check as already
     * true and silently reported success without ever polling for
     * authentication. reagent P1 on PR #2413 (round 3, third pass).
     */
    resetCancelled: () => void;
    /**
     * Clear stale auth-recovery UI (the "Retry Login" bar / any lingering
     * `authNotice`) once we have independent proof the controller is
     * healthy. `canRetry`/`authNotice` are set once, from the mount-time
     * gated launch flow or an explicit recovery attempt, and nothing
     * previously reset them if the agent later became healthy through a
     * DIFFERENT path — e.g. a `controllerstatus` event proving the CLI is
     * alive and running turns, which is exactly what
     * `useControllerStatusEvents`'s continuous `onTurnActive` already
     * tracks for `TurnPhase` reconciliation (Agent1/Agent2 stuck-"Working"
     * incidents). Call this from that same signal so "Retry Login" can't
     * outlive the failure it was reporting — a leak reported live: an
     * agent recovered and was answering messages, but the initial
     * auth_failed launch had left the button stuck showing.
     */
    notifyControllerHealthy: (provesAuth?: boolean) => void;
    /**
     * Kill (if running) and respawn this pane's controller process, then
     * refresh its runtime status. Originally internal-only (used by the
     * login-recovery flows to refresh a stale-but-alive process); also
     * exposed to /login's slash-command handler (a fully separate code path
     * with no access to this hook's closure) so a successful /login on a
     * pane whose persistent controller was already alive actually restarts
     * it onto the refreshed credential — `send_message` only spawns a
     * fresh process when one isn't already running, so without this the
     * next message would bypass every guard in PR #2338
     * (canRetry/loginWaiting/authFailureToPreserve are all correctly
     * cleared by then) and still reach the stale process, reproducing the
     * delayed "Not logged in" failure (codex P1, seventh re-review).
     * See `forceControllerRefresh`'s own doc comment for the full
     * rationale. Best-effort — logs a warning on failure rather than
     * throwing, matching every other call site.
     */
    forceControllerRefresh: (context?: "login") => Promise<boolean>;
    /**
     * Mark a recovery attempt as in flight / resolved, feeding the same
     * shared counter behind `loginWaiting()` that `relogin()`/
     * `loginViaTerminal()` already use internally.
     * Exposed so /login's slash-command handler (a fully separate code
     * path — see `forceControllerRefresh`'s doc comment) can register its
     * own up-to-5-minute poll as an in-flight recovery too. Without this,
     * `loginWaiting()` reads `false` for the entire duration of a /login
     * attempt: a second message the user sends while it's still polling
     * gets held with `authWasKnownBadAtQueueTime: false` (neither
     * `canRetry()` nor `loginWaiting()` is true — mid-turn "auth" failures
     * don't set `canRetry`, and /login never touched `loginWaiting` at
     * all), so if /login then fails, that held message flushes straight to
     * the still-known-bad controller once the phase resets to Idle. Codex
     * P1 on PR #2338 (ninth re-review). Caller MUST call `endRecoveryFlow`
     * exactly once per `beginRecoveryFlow` call (a `finally` block), same
     * contract as the counter's other three callers.
     */
    /**
     * Register a recovery flow. Pass `retryAfterLogin` when the caller drives
     * its own login (i.e. `/login`) — see the implementation's comment.
     */
    beginRecoveryFlow: (retryAfterLogin?: boolean) => void;
    /** Pairs with `beginRecoveryFlow` — see its doc comment. */
    endRecoveryFlow: () => void;
    /**
     * Re-run the CLI auth check against this pane's CURRENT `cmd`/`cmd:env`
     * block meta, without opening any login flow. Used after an external
     * bind event (a different pane, Connectors' Bind-to-Agent menu, or
     * this pane's own `bindExistingAccount` below) to verify the newly
     * bound credential actually works before declaring the pane unblocked.
     * On success, clears `canRetry`/`authNotice` via `notifyControllerHealthy()`
     * and returns `true`; the CALLER is responsible for also clearing a
     * live `state.failure` row if one is showing (reducer-owned, outside
     * this hook — mirror the exact `paneSnapshot(...).failure?.data.code
     * === "auth"` guard `agent-view.tsx`'s `onActiveTurnConfirmed` already
     * uses, so an unrelated concurrent non-auth failure is never silently
     * wiped). See docs/specs/SPEC_AGENT_LOGIN_FLOW_TIGHTENING_2026_09_04.md §2.2.
     */
    recheckAuthAfterBind: () => Promise<boolean>;
    /**
     * Move this pane's agent to `account` through `agent.account.switch` (srv replaces
     * the link, refreshes the pane's auth env and restarts the pane with `--resume`);
     * the composer's account menu and agents use the same door. Deliberately does NOT retry the failed turn or call
     * `recheckAuthAfterBind` itself: binding fires the same
     * `agentidentities:changed:<agentId>` event any other bind source does,
     * and the pane's own subscription to that event (agent-view.tsx) is
     * what re-verifies and unblocks — one code path for "how does a pane
     * recover after a bind," regardless of where the bind came from. See
     * spec §3.4.
     */
    bindExistingAccount: (account: Account) => Promise<void>;
}

/**
 * Build the auth env vars (CLAUDE_CONFIG_DIR etc.) from a provider
 * definition. Async because it ensures the auth dir exists on disk via
 * the host API. Returns undefined on any failure (non-fatal — falls back
 * to whatever the host's default state is).
 */
async function buildAuthEnv(
    blockId: string,
    prov: ProviderDefinition | undefined,
): Promise<Record<string, string> | undefined> {
    if (!prov?.authConfigDirEnvVar || !prov?.authDirName) return undefined;
    try {
        const agentId = getBlockMetaKeyAtom(blockId, "agentId")() as string | undefined;
        const authDir = await ensureProviderAuthDir(prov.id, agentId);
        const env: Record<string, string> = authDir ? { [prov.authConfigDirEnvVar]: authDir } : {};
        if (prov.authExtraEnv) Object.assign(env, prov.authExtraEnv);
        return env;
    } catch {
        return undefined; // non-fatal — fall back to default auth dir
    }
}

/** The string entries of this block's `cmd:env` meta. */
function blockAuthEnv(blockId: string): Record<string, string> {
    const envMeta = getBlockMetaKeyAtom(blockId, "cmd:env")();
    const authEnv: Record<string, string> = {};
    if (envMeta && typeof envMeta === "object") {
        for (const [k, v] of Object.entries(envMeta as Record<string, unknown>)) {
            if (typeof v === "string") authEnv[k] = v;
        }
    }
    return authEnv;
}

/** What every part of the hook shares: the options and this pane's launch-phase store. */
interface ControllerCtx {
    opts: UseAgentControllerStatusOptions;
    store: LaunchPhaseStore;
    dispatch: LaunchPhaseStore["dispatch"];
    /** The last launch stopped on a rejected key, so this pane has no controller. */
    stoppedOnKey?: boolean;
}

function setAuthUrl(c: ControllerCtx, url: string | null) {
    c.dispatch({ type: "AuthUrlSet", url });
}

function setAuthNotice(c: ControllerCtx, notice: string | null) {
    c.dispatch({ type: "AuthNoticeSet", notice });
}

function isCancelled(c: ControllerCtx): boolean {
    return c.store.snapshot().cancelled;
}

// /login and binds join the same counter behind loginWaiting() as the
// pane's own logins: a plain boolean let whichever flow finished first
// clear it while another was still waiting on a credential. Each begin
// needs exactly one end.
function beginRecoveryFlow(c: ControllerCtx, retryAfterLogin?: boolean) {
    c.dispatch({ type: "RecoveryBegan", retryAfterLogin });
}

function endRecoveryFlow(c: ControllerCtx) {
    c.dispatch({ type: "RecoveryEnded" });
}

function notifyControllerHealthy(c: ControllerCtx, provesAuth?: boolean) {
    c.dispatch({ type: "ControllerHealthy", provesAuth });
}

async function startLaunchFlow(c: ControllerCtx) {
    const { opts, dispatch } = c;
    const started = dispatch({ type: "MountStarted" }).some((e) => e.type === "mount-started");
    if (!started) return;
    c.stoppedOnKey = false;
    markAgentOpen(opts.blockId, "launch_start");
    const prov = opts.provider();
    // "success" means the controller registered, not that the login was
    // confirmed: the auth check may have failed transiently and been
    // skipped. Only a confirmed check shows the "Logged in" tag.
    let authConfirmed = false;
    let result: MountResult;
    try {
        // Not awaited here: the launch flow runs its other lookups beside it.
        const authEnv = buildAuthEnv(opts.blockId, prov).then((env) => {
            markAgentOpen(opts.blockId, "auth_env");
            return env;
        });
        result = await runLaunchFlow({
            blockId: opts.blockId,
            provider: prov,
            log: opts.log,
            setLaunchPhase: (phase) => {
                dispatch({ type: "MountPhaseReported", phase });
            },
            authEnv,
            onNotify: opts.onNotify,
            getInitialTermSize: opts.getInitialTermSize,
            onControllerStatus: opts.onControllerStatus,
            onAuthCheckResult: (confirmed) => { authConfirmed = confirmed; },
            onStoppedOnKey: () => { c.stoppedOnKey = true; },
        });
    } catch (err: any) {
        opts.log("error", err?.message ?? String(err), "error");
        result = "error";
    }
    try {
        dispatch({ type: "MountFinished", result, authConfirmed });
        if (result === "success") opts.onReady?.();
    } catch (err: any) {
        opts.log("error", err?.message ?? String(err), "error");
    } finally {
        dispatch({ type: "MountEnded" });
    }
    // First start's button asked for the sign-in before this pane had its agent.
    if (takeSignInRequest(opts.blockId) && result === "auth_failed") void relogin(c, { retryAfterLogin: false });
}

/**
 * Resolve the provider CLI directly when block meta has no `cmd` yet.
 * Falling back to the gated launch flow would trust `CheckCliAuth`'s
 * expired-but-present false positive and skip the login the user asked
 * for (retro-agent-auth-relogin-noop-2026-07-01 H2).
 */
async function resolveCliForRecovery(
    c: ControllerCtx,
    prov: ProviderDefinition,
    action: string,
): Promise<{ cliPath: string } | { error: string }> {
    const { opts } = c;
    opts.log("auth", `${action}: CLI path not in block meta — resolving it directly`, "warn");
    try {
        const r = await resolveProviderCli(prov, opts.blockId);
        // Persist it so the next click reuses it. Best-effort.
        try {
            const oref = MOS.makeORef("block", opts.blockId);
            await RpcApi.SetMetaCommand(TabRpcClient, { oref, meta: { cmd: r.cli_path } });
        } catch { /* non-fatal: next click re-resolves */ }
        return { cliPath: r.cli_path };
    } catch (err: any) {
        const msg = `Couldn't find the ${prov.cliCommand} CLI to run the login: ${err?.message ?? String(err)}`;
        opts.log("auth", msg, "error");
        return { error: msg };
    }
}

/** Force the persistent controller to restart (or register, if none
 *  exists yet) after a login recovery actually persisted a new/refreshed
 *  account. `send_message` only spawns a fresh process when one isn't
 *  already running — an agent whose CLI was already alive (spawned
 *  earlier with the old/missing credential) keeps running on that stale
 *  env forever otherwise. `forcerestart: true` is a no-op when no
 *  controller exists yet (the first-ever-login case — this is that
 *  pane's only registration, since launch-flow.ts bailed on auth_failed
 *  before its own). See
 *  REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_WORKING_2026_07_27.md G4/G5.
 *
 *  Returns whether the restart succeeded: /login must not declare the
 *  pane healthy when it failed. The pane's own logins ignore it
 *  (best-effort). */
async function forceControllerRefresh(c: ControllerCtx, _context: "login" = "login"): Promise<boolean> {
    const { opts } = c;
    try {
        const rts = await registerController(opts.blockId, {
            forceRestart: true,
            termSize: opts.getInitialTermSize?.(),
        });
        if (rts) opts.onControllerStatus?.(rts);
        return true;
    } catch (e: any) {
        const detail = e?.message ?? String(e);
        opts.log(
            "auth",
            `signed in, but couldn't refresh the running agent with the new login — reopen this pane if it still shows as logged out: ${detail}`,
            "warn",
        );
        return false;
    }
}

/** Auth env for recovery actions: block meta `cmd:env` when present, else
 *  the isolated-dir env the launch flow would have used (agent never
 *  launched), so the login lands where the agent will read it. */
async function recoveryAuthEnv(blockId: string, prov: ProviderDefinition): Promise<Record<string, string>> {
    const authEnv = blockAuthEnv(blockId);
    if (Object.keys(authEnv).length > 0) return authEnv;
    return (await buildAuthEnv(blockId, prov)) ?? {};
}

type ReportLoginStep = (s: LoginStep) => void;

/** Whether this pane's sign-in is run in its agent's container (a container agent of a harness that signs in there). */
function runsInContainer(blockId: string, prov: ProviderDefinition, noAccount: boolean): boolean {
    // A Claude agent with no account yet has no container to sign in: this computer's sign-in is what links it one.
    if (noAccount && prov.containerShellSignIn) return false;
    return prov.signInInContainer === true && isContainerAgentMode(getBlockMetaKeyAtom(blockId, "agentMode")());
}


/** The CLI path for a login: block meta's once the agent has launched, else resolved now.
 *  Null when it can't be found (the failure is already reported). */
async function loginCliPath(
    c: ControllerCtx,
    prov: ProviderDefinition,
    via: LoginVia,
    id: number,
    step: ReportLoginStep,
    inContainer: boolean,
): Promise<string | null> {
    // A container agent's sign-in runs in its container: this computer's copy of the CLI is not asked for (or installed).
    if (inContainer) return prov.cliCommand;
    // The CLI path and auth env are in block meta once the agent has
    // launched; reuse them.
    const known = getBlockMetaKeyAtom(c.opts.blockId, "cmd")() as string | undefined;
    if (known) return known;
    step({ step: "resolving-cli" });
    const resolved = await resolveCliForRecovery(c, prov, via === "relogin" ? "re-login" : "login via terminal");
    if ("error" in resolved) {
        c.dispatch({ type: "LoginFailed", id, failure: { kind: "error", message: resolved.error } });
        return null;
    }
    // Finding (or installing) the CLI takes seconds: a sign-in cancelled meanwhile goes no further.
    return isCancelled(c) ? null : resolved.cliPath;
}

/** Run the provider's login and confirm it signed in. `choice`: the sign-in picked from a harness's menu, run in place of the catalog's. */
async function runLoginAndConfirm(
    c: ControllerCtx,
    harness: ProviderDefinition,
    via: LoginVia,
    harnessCliPath: string,
    step: ReportLoginStep,
    inContainer: boolean,
    choice?: LoginChoice,
): Promise<LoginConfirmation> {
    const { opts } = c;
    if (inContainer && harness.containerShellSignIn) {
        step({ step: "provider-login", linkCapture: true });
        return signInToContainer({
            provider: harness,
            blockId: opts.blockId,
            setAuthUrl: (url) => setAuthUrl(c, url),
            log: opts.log,
            isCancelled: () => isCancelled(c),
            onWaiting: (deadlineMs) => step({ step: "awaiting-completion", deadlineMs }),
        });
    }
    const { provider: prov, cliPath } = choice ? choiceTarget(harness, harnessCliPath, choice) : { provider: harness, cliPath: harnessCliPath };
    const authEnv = await recoveryAuthEnv(opts.blockId, prov);
    const agentDefinitionId = getBlockMetaKeyAtom(opts.blockId, "agentId")() as string | undefined;
    // A terminal login skips the link capture; so does a provider
    // whose CLI never prints a link.
    const skipTier1 = via === "terminal" || prov.headlessLoginUrlUnsupported === true;
    step({ step: "provider-login", linkCapture: !skipTier1 });
    // The terminal's hint is for a login that runs in a terminal, not one the panel shows the link of while it polls.
    let terminalOpen = skipTier1;
    return logInAndConfirm({
        provider: prov,
        loginId: newLoginId(opts.blockId),
        cliPath,
        authEnv,
        setAuthUrl: (url) => setAuthUrl(c, url),
        log: opts.log,
        isCancelled: () => isCancelled(c),
        // Links a new account to THIS agent
        // (PLAN_LOGIN_SINGLE_PATH_CONSOLIDATION_2026_07_20.md §7).
        linkTarget: agentDefinitionId ? { blockId: opts.blockId, agentDefinitionId } : undefined,
        // Refresh the account already bound here instead of minting
        // and orphaning a new one on every retry.
        existingAccountId: agentDefinitionId ? await accountToReconnect(agentDefinitionId, prov) : undefined,
        skipTier1,
        allowTerminalFallback: via === "terminal" || prov.headlessLoginUrlUnsupported === true,
        containerBlockId: inContainer ? opts.blockId : undefined,
        // Relogin keeps the in-app session open in runProviderLogin
        // (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.1).
        ...(via === "relogin" ? { awaitTier1Completion: true } : {}),
        onTierChange: (event) => {
            if (event.tier === "fallback") terminalOpen = true;
            step(event.tier === "fallback" ? { step: "fallback" } : { step: "awaiting-completion", deadlineMs: event.deadlineMs, hint: terminalOpen ? prov.terminalLoginHint : undefined });
        },
    });
}

/** A login that signed in: restart a stale process, tell the pane, then retry or start up. */
async function onLoginSignedIn(c: ControllerCtx, id: number, retryAfterLogin: boolean, email: string | null, unconfirmed?: boolean) {
    const { opts } = c;
    opts.log("auth", retryAfterLogin ? "Login successful — retrying…" : "Login successful");
    c.dispatch({ type: "LoginSucceeded", id });
    if (c.store.snapshot().recoveryFlows <= 1) opts.onRefusalAnswered?.();
    const srvRunsIt = srvHoldBeforeRestart(opts.blockId); // Asked before the restart (own-send.ts).
    // Restart a stale process BEFORE anything is resent to it.
    await forceControllerRefresh(c);
    opts.onLoginSuccess?.(email, unconfirmed);
    // loginWaiting() must read false before the resend below:
    // useAgentCommands' fast-fail guard checks it on every send.
    c.dispatch({ type: "LoginRecoveryReleased", id });
    if (retryAfterLogin) {
        opts.onRecovered?.(srvRunsIt());
    } else if (opts.onSignedInUnsent && refusedSendOf(opts.blockId)) {
        // Typed while signed out, and this sign-in was made here: it is sent, not left in the box.
        opts.onSignedInUnsent();
    } else {
        // No turn ever ran: send the startup sequence instead.
        // onReady self-guards on `agent:sessionid`.
        opts.onReady?.();
    }
}

/** A container's Claude sign-in: nothing is restarted, as each turn is its own process and a restart would drop the message
 *  srv keeps. srv sends that one by itself once its next look at the container finds it signed in. */
function onContainerSignedIn(c: ControllerCtx, id: number, retryAfterLogin: boolean, srvRunsIt: () => boolean, email: string | null) {
    const { opts } = c;
    opts.log("auth", "Signed in inside the agent's container");
    c.dispatch({ type: "LoginSucceeded", id });
    if (c.store.snapshot().recoveryFlows <= 1) opts.onRefusalAnswered?.();
    opts.onLoginSuccess?.(email);
    c.dispatch({ type: "LoginRecoveryReleased", id });
    const done = email ? t("containerSignIn.doneAs", { email }) : t("containerSignIn.done");
    setGoodNotice(opts.blockId, done);
    setAuthNotice(c, done);
    if (retryAfterLogin) opts.onRecovered?.(srvRunsIt());
    else if (opts.onSignedInUnsent && refusedSendOf(opts.blockId)) opts.onSignedInUnsent();
    else opts.onSignedInIdle?.();
}

function onLoginNotSignedIn(c: ControllerCtx, via: LoginVia, id: number, result: Exclude<LoginConfirmation, { kind: "signed-in" }>) {
    const failed = c.dispatch({ type: "LoginFailed", id, failure: result }).find((e) => e.type === "login-failed");
    if (via === "terminal" && result.kind === "not-detected" && failed?.type === "login-failed" && failed.notice) {
        c.opts.log("auth", failed.notice, "warn");
    }
}

/** The pane's own login: "Log in" / "Login Again" (relogin) or "Login via
 *  terminal". One at a time; the reducer drops a second request. */
async function runPaneLogin(c: ControllerCtx, via: LoginVia, retryAfterLogin: boolean, choice?: LoginChoice) {
    const { opts, store, dispatch } = c;
    if (store.snapshot().login) return;
    const noAccount = store.snapshot().canRetry; // Read before the request, which clears it.
    const prov = opts.provider();
    if (!prov) {
        opts.log("auth", `${via === "relogin" ? "re-login" : "login via terminal"}: no active provider`, "warn");
        return;
    }
    // Every sign-in of the pane passes here, the terminal's too.
    if (hostSignInCannotReach(opts.blockId, prov, noAccount)) {
        setAuthNotice(c, t("containerSignIn.notReached"));
        return;
    }
    const startedEvent = dispatch({ type: "LoginRequested", via, retryAfterLogin }, "user")
        .find((e) => e.type === "login-started");
    if (!startedEvent || startedEvent.type !== "login-started") return;
    const id = startedEvent.id;
    // The panel names the provider this signs in to (Pi: GitHub Copilot), not the harness that runs it.
    setLoginSubject(opts.blockId, choice ? subjectOfChoice(choice, prov.displayName) : null);
    const step: ReportLoginStep = (s) => {
        dispatch({ type: "LoginStepReported", id, ...s });
    };
    try {
        // A provider with only a key (OpenRouter) has no sign-in to run: the panel's key box is the whole flow, and saving
        // a key (or Cancel) ends it, as it ends a sign-in.
        if (choice?.keyOnly) {
            step({ step: "awaiting-key" });
            await new Promise<void>((resolve) => keyWaits.set(opts.blockId, resolve));
            keyWaits.delete(opts.blockId);
            return;
        }
        const inContainer = via !== "terminal" && runsInContainer(opts.blockId, prov, noAccount);
        const cliPath = await loginCliPath(c, prov, via, id, step, inContainer);
        if (cliPath === null) return;
        step({ step: "cli-ready" });
        // Asked before the sign-in: srv can send what it holds before this pane hears that the sign-in worked (own-send.ts).
        const heldBySrv = srvHoldBeforeRestart(opts.blockId);
        const result = await runLoginAndConfirm(c, prov, via, cliPath, step, inContainer, choice);
        if (result.kind === "signed-in" && inContainer && prov.containerShellSignIn) onContainerSignedIn(c, id, retryAfterLogin, heldBySrv, result.email);
        else if (result.kind === "signed-in") await onLoginSignedIn(c, id, retryAfterLogin, result.email, result.unconfirmed);
        else onLoginNotSignedIn(c, via, id, result);
    } catch (err: any) {
        const msg = `${via === "relogin" ? "Re-login failed" : "Terminal login failed"}: ${err?.message ?? String(err)}`;
        opts.log("auth", msg, "error");
        dispatch({ type: "LoginFailed", id, failure: { kind: "error", message: msg } });
    } finally {
        setLoginSubject(opts.blockId, null);
        dispatch({ type: "LoginEnded", id });
    }
}

// The login's window opens inside the click (its URL comes later), and is
// closed on every way out of the flow if no URL used it (login-window.ts).
function relogin(c: ControllerCtx, reloginOpts: ReloginOpts = {}) {
    if (c.store.snapshot().login) return Promise.resolve();
    const prov = c.opts.provider();
    // A harness that fronts several sign-ins (Pi) asks which one, at the click that asked for the login.
    if (prov?.loginChoices && prov.loginChoices.length > 1 && !reloginOpts.choice && reloginOpts.event) {
        chooseLogin(c, prov.loginChoices, reloginOpts, reloginOpts.event);
        return Promise.resolve();
    }
    // A harness with one in-app sign-in (Hermes: the Nous Portal) has nothing to ask: "Log in" runs it.
    const choice = reloginOpts.choice ?? (prov?.loginChoices?.length === 1 ? prov.loginChoices[0] : undefined);
    // A pick is a link-capturing sign-in, so it holds a window as any other does.
    return withLoginWindow(choice ? {} : prov, () => runPaneLogin(c, "relogin", reloginOpts.retryAfterLogin ?? true, choice));
}

/** The menu of sign-ins at the click: each pick signs in in the app; the last is the harness's own terminal login. */
function chooseLogin(c: ControllerCtx, choices: LoginChoice[], reloginOpts: ReloginOpts, event: MouseEvent) {
    const retryAfterLogin = reloginOpts.retryAfterLogin ?? true;
    const items: ContextMenuItem[] = choices.map((choice) => ({ label: choice.label, click: () => void relogin(c, { retryAfterLogin, choice }) }));
    items.push({ type: "separator" }, { label: t("providerCatalog.piChoice.elsewhere"), click: () => void loginViaTerminal(c, { retryAfterLogin }) });
    ContextMenuModel.showContextMenu(items, event);
}

// A real visible terminal, so the browser OAuth works: runProviderLogin's
// tier 3, with tier 1 skipped since the user asked for a terminal.
function loginViaTerminal(c: ControllerCtx, terminalOpts: { retryAfterLogin?: boolean } = {}) {
    // A terminal of this computer signs in this computer's copy of the CLI, which a container agent never reads: Claude's is
    // its Shell drawer, which runs in the container, and any other is the one "Log in" runs.
    const prov = c.opts.provider();
    const noAccount = c.store.snapshot().canRetry;
    const shellCommand = shellSignInCommand(c.opts.blockId, prov, noAccount);
    if (shellCommand) return signInInShell(c.opts.blockId, shellCommand, (n) => setAuthNotice(c, n));
    if (prov !== undefined && runsInContainer(c.opts.blockId, prov, noAccount)) return relogin(c, { retryAfterLogin: terminalOpts.retryAfterLogin });
    return runPaneLogin(c, "terminal", terminalOpts.retryAfterLogin ?? true);
}

/** The agent turned out to be signed in while this pane's own sign-in was still pending: end that sign-in. */
function endSignInDoneElsewhere(c: ControllerCtx) {
    if (!c.store.signInPending()) return;
    c.opts.log("auth", "Signed in elsewhere; ending the sign-in this pane started");
    cancelLogin(c);
    c.dispatch({ type: "SignedInElsewhere" });
}

/** The key-only logins waiting for a key, by pane: Cancel (or closing the pane) ends one. Keyed by the pane, not by the
 *  hook's own context: the panel's Cancel can belong to another use of the hook in the same pane than the click that began
 *  the login. The shared cancelled flag is no signal, as the next start resets it before a poll could see it. */
const keyWaits = new Map<string, () => void>();

function cancelLogin(c: ControllerCtx) {
    // The panel names this sign-in: Cancel closes it at once, whether or not a login is still winding down behind it.
    setLoginSubject(c.opts.blockId, null);
    keyWaits.get(c.opts.blockId)?.();
    c.dispatch({ type: "CancelRequested" }, "user");
    // This pane's sign-in by name: the one slot may hold another pane's, which this Cancel is not about.
    loginBackend().cancel({ closeTerminal: true, loginId: paneLoginId(c.opts.blockId) ?? "" }).catch(() => {});
    c.opts.log("auth", "login cancelled", "warn");
}

// "Use terminal instead" — AuthUrlBox's secondary action
// (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.3 surface 2). Shown for
// relogin's sessions and /login's, so it waits on the shared recovery
// counter (which both feed) rather than the pane's own login, then starts
// the terminal login once the cancelled one has torn down. The backstop
// is generous: a poll tick can sit inside a 10 s auth-check RPC.
async function useTerminalInstead(c: ControllerCtx) {
    // Read before cancelling: teardown resets it. For a /login session
    // that declared nothing this is false, so onReady rather than a retry.
    const intent = c.store.snapshot().retryIntent;
    cancelLogin(c);
    const waiting = () => c.store.snapshot().recoveryFlows > 0;
    const deadline = Date.now() + 20_000;
    while (waiting() && Date.now() < deadline) {
        await sleep(200);
    }
    if (waiting()) {
        // Never fail silently (retro-agent-auth-relogin-noop-2026-07-01 §5.1).
        setAuthNotice(
            c,
            "The previous login attempt is taking longer than expected to stop. " +
            "Please wait a moment and try “Sign in with terminal” again.",
        );
        return;
    }
    // The user switched flows; the cancelled one's notice doesn't apply.
    setAuthNotice(c, null);
    // A switch of mechanism, not a new decision: keep the same intent.
    await loginViaTerminal(c, { retryAfterLogin: intent });
}

async function startAfterKey(c: ControllerCtx) {
    cancelLogin(c);
    const deadline = Date.now() + 20_000;
    while (c.store.snapshot().recoveryFlows > 0 && Date.now() < deadline) {
        await sleep(200);
    }
    if (c.store.snapshot().recoveryFlows > 0) {
        setAuthNotice(c, "The browser sign-in is taking longer than expected to stop. Try again in a moment.");
        return;
    }
    setAuthNotice(c, null);
    await startLaunchFlow(c);
}

/** The pane's credential answers again. A launch that stopped on a rejected key registered no controller, so it runs now. */
function healthyAgain(c: ControllerCtx): true {
    notifyControllerHealthy(c);
    if (c.stoppedOnKey) void startLaunchFlow(c);
    return true;
}

async function recheckAuthAfterBind(c: ControllerCtx): Promise<boolean> {
    const { opts } = c;
    const prov = opts.provider();
    if (!prov) return false;
    // Check the env this pane will actually spawn with (after a bind,
    // the newly-bound account's dir), never a freshly derived one.
    // A container agent has no host CLI to run the check with (its CLI is in
    // its container): the bind is trusted, and the turn's own credential gate
    // reports an account that doesn't work.
    if (isContainerAgentMode(getBlockMetaKeyAtom(opts.blockId, "agentMode")())) {
        return healthyAgain(c);
    }
    const cliPath = getBlockMetaKeyAtom(opts.blockId, "cmd")() as string | undefined;
    if (!cliPath) return false;
    const env = blockAuthEnv(opts.blockId);
    const agentDefinitionId = getBlockMetaKeyAtom(opts.blockId, "agentId")() as string | undefined;
    if (agentDefinitionId) {
        const bound = await boundAccountDir(agentDefinitionId, prov.id);
        if (bound.key) {
            // An agent on its own model server does not use the key, bad or not (as at launch).
            if (bound.keyValid === false && !usesOwnModelServer(prov.baseUrlEnvVar, env)) return false;
            return healthyAgain(c);
        }
    }
    try {
        const result = await checkCliAuth(cliPath, prov.authCheckCommand, prov.id === "gemini" ? geminiCheckEnv(opts.blockId, env) : env, 10000);
        if (!result.authenticated) return false;
        return healthyAgain(c);
    } catch {
        // A harness with no sign-in command answers "can't tell" this way, which is not a reason to stay blocked.
        // Otherwise a transient RPC error: still blocked, and the next bind event or a manual retry gets another chance.
        if (!prov.signInHelp) return false;
        return healthyAgain(c);
    }
}

/** Move the agent to `account`; true when a container agent's starter prompt is to be sent after. */
async function switchAgentAccount(
    c: ControllerCtx,
    agentDefinitionId: string,
    account: Account,
    stoppedAtSignIn: boolean,
): Promise<boolean> {
    const { opts } = c;
    let sendStarterPrompt = false;
    try {
        const r = await RpcApi.AgentAccountSwitchCommand(TabRpcClient, {
            agent_id: agentDefinitionId,
            account: account.id,
            when: "after_turn",
        });
        // Connectors' account cards and open detail list agents from the links.
        notifyLinksChanged();
        // Linked, but a pane did not restart on it: it uses the account when it next starts.
        if (r.failed.length > 0) setAuthNotice(c, r.failed.join(" "));
        // Another pane of this agent is in a turn: the move waits for it.
        else if (r.status === "queued") setAuthNotice(c, `Moves to ${r.account_label} when the turn ends.`);
        if (r.failed.length === 0) {
            opts.onAccountBound?.(account.display_name || account.name);
            if (isContainerAgentMode(getBlockMetaKeyAtom(opts.blockId, "agentMode")())) {
                // Nothing has started this agent's container yet.
                prestartContainerAgent(opts.blockId, opts.log);
                sendStarterPrompt = stoppedAtSignIn;
            }
        }
    } catch (e: any) {
        // A failed link upsert surfaces as a notice, like every other
        // failed recovery here (callers don't attach their own catch).
        const msg = `Couldn't bind "${account.name}": ${e?.message ?? String(e)}`;
        opts.log("auth", msg, "error");
        setAuthNotice(c, msg);
    } finally {
        endRecoveryFlow(c);
    }
    return sendStarterPrompt;
}

async function bindExistingAccount(c: ControllerCtx, account: Account): Promise<void> {
    const agentDefinitionId = getBlockMetaKeyAtom(c.opts.blockId, "agentId")() as string | undefined;
    if (!agentDefinitionId) return;
    // Never retries a turn, so it declares no intent, but it is still an
    // in-flight recovery for loginWaiting().
    beginRecoveryFlow(c);
    setAuthNotice(c, null);
    // The launch flow stopped at "sign in" (a container agent has no account until one is bound). One stopped on a
    // rejected key runs again by itself (healthyAgain) and sends the starter prompt from there.
    const stoppedAtSignIn = c.store.snapshot().authStatus === "unauthenticated" && !c.stoppedOnKey;
    const sendStarterPrompt = await switchAgentAccount(c, agentDefinitionId, account, stoppedAtSignIn);
    // A first start sends the starter prompt, as one with an account already does (the launch flow's success
    // path), so the user never has to type to wake it. After the recovery flow ends and the pane no longer
    // counts as signed out (the bind is trusted for a container agent, see recheckAuthAfterBind): a send
    // fast-fails while either holds. onReady self-guards on `agent:sessionid`.
    if (sendStarterPrompt) {
        notifyControllerHealthy(c);
        c.opts.onReady?.();
    }
}

export function useAgentControllerStatus(
    opts: UseAgentControllerStatusOptions,
): UseAgentControllerStatus {
    const store = createLaunchPhaseStore(opts.blockId);
    const c: ControllerCtx = { opts, store, dispatch: store.dispatch };

    // Derived spinner state — caller wires this into the AgentFooter loading prop
    // A remote pane launches nothing here, so it is never waiting for a launch. One waiting for the keyring loads nothing.
    const isLoading = createMemo(
        () => !isRemotePane(opts.blockId) && !waitsForKeyring(opts.blockId) && (store.mountRunning() || !store.agentReady())
    );
    // A pane whose environment is sealed with a key in a locked keyring starts after the unlock.
    const keyring = createKeyringGate(opts.blockId);
    onCleanup(() => keyring.dispose());

    // Pane closed: cancel the sign-in this pane asked for, if it asked for one. Its id is recorded before the CLI
    // starts, so a CLI spawned before loginWaiting() turns true is not orphaned; and the cancel names it, so a sign-in
    // running for another pane is left alone.
    onCleanup(() => {
        c.dispatch({ type: "Disposed" });
        keyWaits.get(c.opts.blockId)?.();
        const mine = paneLoginId(c.opts.blockId);
        if (mine !== undefined) loginBackend().cancel({ loginId: mine }).catch(() => {});
    });

    return {
        authUrl: store.authUrl,
        setAuthUrl: (url) => setAuthUrl(c, url),
        authNotice: store.authNotice,
        setAuthNotice: (notice) => setAuthNotice(c, notice),
        canRetry: store.canRetry,
        flowRunning: store.mountRunning,
        agentReady: store.agentReady,
        isLoading,
        loginWaiting: store.loginWaiting,
        signInPending: store.signInPending,
        endSignInDoneElsewhere: () => endSignInDoneElsewhere(c),
        launchPhase: store.phase,
        authStatus: store.authStatus,
        startLaunchFlow: () => keyring.start(() => startLaunchFlow(c)),
        relogin: (reloginOpts) => relogin(c, reloginOpts),
        loginViaTerminal: (terminalOpts) => loginViaTerminal(c, terminalOpts),
        useTerminalInstead: () => useTerminalInstead(c),
        startAfterKey: () => startAfterKey(c),
        notifyControllerHealthy: (provesAuth) => notifyControllerHealthy(c, provesAuth),
        forceControllerRefresh: (context) => forceControllerRefresh(c, context),
        cancelLogin: () => cancelLogin(c),
        isCancelled: () => isCancelled(c),
        resetCancelled: () => {
            c.dispatch({ type: "CancelReset" });
        },
        beginRecoveryFlow: (retryAfterLogin) => beginRecoveryFlow(c, retryAfterLogin),
        endRecoveryFlow: () => endRecoveryFlow(c),
        recheckAuthAfterBind: () => recheckAuthAfterBind(c),
        bindExistingAccount: (account) => bindExistingAccount(c, account),
    };
}
