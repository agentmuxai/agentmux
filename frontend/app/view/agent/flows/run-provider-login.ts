// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * runProviderLogin — the SOLE entry point for triggering a provider login
 * anywhere in the app: `/login`, the "Login Again" failure-banner action,
 * and the gated launch flow's auto-login-on-open (which also backs the
 * "Retry Login" button).
 *
 * `getApi().runCliLogin` — the raw host primitive this wraps — must NOT be
 * called directly from anywhere else. It was, once: `launch-flow.ts` had its
 * own independent call + hand-rolled "no URL captured" handling that
 * silently diverged from this file's, and kept a stuck-forever "Working…"
 * spinner alive for the single most common way a user hits this (opening
 * any pane while unauthenticated) even after `/login` and "Login Again"
 * were fixed. See retro-login-three-code-paths-2026-07-20. A test
 * (`run-cli-login-single-caller.test.ts`) pins that raw primitive to exactly
 * one call site — this file's `forceProviderLogin` import — so a new direct
 * caller fails a test instead of silently reintroducing that gap. If you're
 * adding a new UI surface that can trigger a login, call `runProviderLogin`,
 * not `forceProviderLogin` and not `getApi().runCliLogin`.
 *
 * Three tiers, each tried only if the previous one couldn't complete:
 *
 *   1. `forceProviderLogin` — spawn the CLI headless/piped (or on a PTY for
 *      `requiresLoginTty` providers) and scrape a login URL from its
 *      output. Fast, and the right answer for any provider whose CLI prints
 *      one — which since SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md
 *      includes Claude: the pinned CLI (2.1.198+) prints the full PKCE
 *      authorize URL under our PTY spawn and accepts a pasted code on
 *      stdin, superseding the earlier "v2.1.x never prints one" verdict
 *      (retro-headless-login-browser-open-2026-07-20 §1, whose factual
 *      basis was v2.1.183). Older CLIs that print nothing are covered by
 *      the behavior-gate: no URL within the capture window → fall through
 *      to tiers 2/3 unchanged, no version check anywhere. The account dir
 *      is minted (see below) and pointed at BEFORE this tier runs, for
 *      every oauth-class provider, so the credential lands in an isolated
 *      dir, not an untracked shared one. Two completion contracts:
 *        - Default: tier 1 doesn't confirm completion itself — it returns
 *          "opened" immediately so its caller can show the auth-url box
 *          and poll at its own pace — so the caller MUST call the exported
 *          `persistAndLinkAccount` once its own poll confirms success, or
 *          the minted account never actually gets persisted/linked
 *          (reagent P0 on #2263 — see that function's doc comment).
 *        - `awaitTier1Completion`: the call itself stays alive as the
 *          in-app login session (spec §3.1) — it polls for the child
 *          exiting AND credential material landing in the isolated dir,
 *          persists+links on success, and returns "inapp-success" /
 *          "inapp-timeout". For callers that want the whole session
 *          managed here instead of hand-rolling the poll.
 *   2. **(removed 2026-08-31)** — was `seedGlobalLogin` + `persistSeededAccount`,
 *      Claude only: if the user already had a valid login in their personal
 *      `~/.claude`, copy it into the isolated dir and register an account from
 *      it, with no browser and no user action. That defeated per-channel
 *      isolation by construction (a fresh channel silently inherited the
 *      operator's personal credential and reported a "login" that never
 *      happened in that channel) — see
 *      `docs/analysis/ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31.md` #3.
 *      Tier numbering is left as 1/3 rather than renumbering, so existing
 *      references to "tier 3" in specs, tests, and review threads stay valid.
 *   3. `openTerminal` — last resort, a real per-account dir minted up
 *      front for EVERY oauth-class provider. **One completion strategy for
 *      all of them** (unified 2026-08-31): the config-dir env var is left
 *      pointed AT the isolated dir so the login writes there directly, then
 *      polled via `pollForCliAuthReady` (asks the CLI's own auth-check
 *      command whether it's authenticated in that dir). Claude previously had
 *      its env var stripped so the login landed in the global `~/.claude` and
 *      was copied back — the removed bypass above. Needs the user to actually
 *      finish the OAuth flow in their browser, so this tier polls for up to 5
 *      minutes instead of returning immediately.
 *
 * Before this existed, tier 1 failing meant `/login` and "Login Again" both
 * dead-ended on an error message telling the user to go click a *different*
 * button ("Sign in with terminal") themselves. Tiers 2 and 3 are exactly what
 * that other button already did — this just tries it automatically instead
 * of requiring the user to know which button fixes a URL-less CLI.
 */

import { getApi } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { sleep } from "@/util/util";
import { TabRpcClient } from "@/app/store/rpc-util";
import { mergeBlockEnv } from "@/app/store/block-meta";
import { forceProviderLogin, type ForceLoginParams } from "./force-login";
import { codeDeliveredAt, loginBackend } from "./login-backend";
import { whyFromStoreProblem, type NotStoredWhy } from "@/app/agent-model/login-store-notice";
import { ensureAccountDir, persistSeededAccount } from "./register-seeded-account";
import { companionCliEnv } from "../providers/companion-env";
import { accountLoginArgs, mintsAccountDir, withAccountEnv } from "./agy-account";

export interface RunProviderLoginParams extends ForceLoginParams {
    provider: ForceLoginParams["provider"] & {
        id: string;
        authConfigDirEnvVar: string;
        authCheckCommand: string[];
        authType?: string;
    };
    /** Polled during the tier-3 wait; return true to abort early (e.g. the user hit Cancel). */
    isCancelled?: () => boolean;
    /** When set, a newly-registered account (tier 3, or the awaited
     *  tier-1 session) is linked to this agent definition. Omit for a
     *  pre-launch flow with no agent yet; that flow's own launch-time
     *  reconcile links the account once one is created.
     *  `blockId` is optional (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md
     *  §3.3 surface 3): when present, the block's `cmd:env` is ALSO updated
     *  to point at the isolated dir — the pane-level recovery case (an
     *  already-running agent that needs its live env refreshed right now).
     *  Callers with no live pane (Connectors' bare Connect, or a per-binding
     *  re-login when the agent has no open pane) still get the
     *  account linked; the next spawn resolves the dir fresh regardless. */
    linkTarget?: { blockId?: string; agentDefinitionId: string };
    /** Reconnect (not fresh-connect) into this account id, if set — threaded
     *  through to tier 3's account-dir minting so the SAME account's
     *  isolated dir is reused/refreshed instead of a new one being minted.
     *  Omit for a genuinely fresh connect. Callers that already know this
     *  agent has a bound account for this provider (e.g. a retry after a
     *  failed login) should always pass it — otherwise every retry mints
     *  and orphans a brand-new account instead of refreshing the one
     *  already in use. */
    existingAccountId?: string;
    /** A login that adds an account (the Accounts view's Connect). agy makes a folder of its own only for this or a reconnect:
     *  an agy agent's own sign-in panel stays the machine's agy login (`agy-account.ts`). */
    addAccount?: boolean;
    /** Fired as soon as tier 3 registers a real IdentityAccount row —
     *  before `linkTarget`'s own linking (if any). Callers that need to know
     *  the resulting account id/dir for their own purposes (e.g. rebuilding
     *  a local `authEnv` copy to recheck auth status against the NEW
     *  isolated dir, since `finalizeAccount` only updates the persisted
     *  block meta — a caller's own in-memory `authEnv` variable is never
     *  refreshed by this function; or the New Agent modal selecting the
     *  newly-created account in its dropdown) should use this instead of
     *  threading a new return shape through `runProviderLogin` —
     *  `linkTarget`-driven pane callers that don't need the value don't
     *  have to care it exists. */
    onAccountRegistered?: (accountId: string, dir: string) => void;
    /** Skip tier 1 (headless URL-capture) entirely and go straight to tier 3.
     *  For providers where tier 1 is a documented, unconditional dead end —
     *  e.g. `requiresLoginTty` providers, whose CLI opens its own browser
     *  in-process and needs a real console no piped/PTY spawn has — skipping
     *  avoids a pointless ~15s wait for an attempt that cannot succeed, and
     *  (for callers that need a completion signal, which tier 1 alone doesn't
     *  provide) keeps the "opened, now what?" case structurally unreachable
     *  rather than something every caller has to defend against. Also the
     *  right default for a caller whose UI already explicitly says "login
     *  via terminal" (the user has already opted into a real console, no
     *  point trying headless first). Default false — existing callers are
     *  unaffected. */
    skipTier1?: boolean;
    /** Permit the browser-login attempt to fall back to an interactive terminal.
     *  This is false for the normal Login action; only an explicit terminal
     *  action should open a terminal. */
    allowTerminalFallback?: boolean;
    /** When set and tier 1 captures a URL, do NOT return "opened" — stay in
     *  the call as the in-app login session
     *  (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.1): keep the login
     *  child alive, poll for completion (child exit + credential material in
     *  the minted isolated dir), persist+link the account on success, and
     *  return "inapp-success" (or "inapp-timeout" on timeout/cancel). The
     *  pasted-code path needs nothing extra here — the caller's auth-url UI
     *  delivers codes to the SAME child via `setProviderAuth`, and this
     *  poll observes the resulting completion. Default false: the caller
     *  polls an "opened" login itself (login-and-confirm.ts does, for
     *  /login). */
    awaitTier1Completion?: boolean;
    /** Reports tier transitions as they actually happen, so a caller
     *  showing a phase/deadline (see launch-phase.ts) can keep it accurate
     *  instead of freezing on whatever it guessed before this call started.
     *  Without this, a caller that sets e.g. "waiting for login link, up to
     *  15s" before calling this function has no way to know when tier 1
     *  actually gives up and tier 3 (which can run for up to 5 more
     *  minutes) takes over — the displayed countdown hits 0 and just sits
     *  there for the rest of the wait. reagent P1 on PR #2300. */
    onTierChange?: (event:
        | { tier: "fallback" } // tier 1 conclusively failed; heading to tier 3
        | { tier: "polling"; deadlineMs: number } // a terminal opened; now polling for completion
        | { tier: "inapp-waiting"; deadlineMs: number } // awaitTier1Completion only: URL captured; now waiting for the in-app login to complete
    ) => void;
}

export type ProviderLoginOutcome =
    | "opened" // tier 1: browser/pane opened with a captured URL (caller polls for completion itself)
    | "inapp-success" // tier 1 + awaitTier1Completion: in-app login completed (child done, credential landed) and the account was persisted/linked here
    | "inapp-timeout" // tier 1 + awaitTier1Completion: URL captured, but no completion within the window (or cancelled) — no automatic tier 3 fallback; the user already has the URL in hand
    | "inapp-ended" // tier 1 + awaitTier1Completion: the login child exited without a credential (a code it did not accept, or it was closed), well before the window ran out
    | "inapp-no-keychain" // tier 1 + awaitTier1Completion: macOS has no login keychain to keep the sign-in in; found before the person did the flow
    | "inapp-unfinished" // tier 1 + awaitTier1Completion: the code was sent to the login and it still did not finish (stuck after the code, not slow to authorize)
    | "browser-unavailable" // normal browser login could not capture a URL; no terminal was opened
    | "terminal-success" // tier 3: terminal login completed and was detected
    | "terminal-cli-signed-in" // tier 3, cli-managed provider: the CLI's own check passed; there is no account to save
    | "terminal-wizard-ended" // tier 3, cli-managed provider with no status command (Hermes' wizard): its terminal closed; nothing says it took
    | "terminal-timeout" // tier 3: terminal opened, but no login within 5 min (or cancelled)
    | "terminal-closed" // tier 3: the person closed the terminal before a login was detected
    | "terminal-unavailable"; // tier 3 itself couldn't open (e.g. unsupported platform)

async function finalizeAccount(
    p: RunProviderLoginParams,
    accountId: string,
    dir: string,
): Promise<void> {
    if (!p.linkTarget) return;
    try {
        await RpcApi.LinkAgentIdentityCommand(TabRpcClient, {
            agent_id: p.linkTarget.agentDefinitionId,
            account_id: accountId,
            provider: p.provider.id,
        });
    } catch (e: any) {
        p.log(
            "auth",
            `account created but couldn't be linked to this agent: ${e?.message ?? String(e)}`,
            "warn",
        );
        return;
    }
    // Best-effort live-pane env refresh — only when a block actually exists
    // (the pane-level recovery case). Connectors' bare Connect and a re-login
    // for an agent with no open pane have nothing to refresh here;
    // the link above is already durable, and the next spawn resolves the
    // account's dir fresh regardless of this pane-local cache.
    if (!p.linkTarget.blockId) return;
    try {
        await mergeBlockEnv(p.linkTarget.blockId, { ...p.authEnv, [p.provider.authConfigDirEnvVar]: dir });
    } catch {
        // Best-effort — the account is linked either way; the next full
        // resolve (relaunch, or the resolver's own per-turn injection) will
        // still find it even if this specific pane's cached env is stale.
    }
}

/** For the tier-1 ("opened") outcome specifically: `runProviderLogin` mints
 *  the account dir and fires `onAccountRegistered` with it up front, but
 *  does NOT persist or link it — tier 1 doesn't confirm completion itself
 *  (it returns immediately so the caller can show the auth-url box), and
 *  persisting an account row before anything has actually logged in would
 *  be premature. A caller that does its own completion polling for the
 *  "opened" case (login-and-confirm.ts's `logInAndConfirm`) must call
 *  this once ITS OWN poll confirms `authenticated:
 *  true` — using the `accountId`/`dir` it captured from
 *  `onAccountRegistered` — to actually persist and link the account.
 *  Without this call, a tier-1 login that appears to succeed still leaves
 *  no real IdentityAccount behind, and the resolver's spawn gate blocks
 *  the agent on its very next spawn regardless of how the CLI's own
 *  check reports it now (reagent P0 on #2263). */
export async function persistAndLinkAccount(
    p: RunProviderLoginParams,
    accountId: string,
    dir: string,
): Promise<boolean> {
    if (await persistSeededAccount(p.provider.id, accountId, dir, p.log)) {
        await finalizeAccount(p, accountId, dir);
        return true;
    }
    return false;
}

/** Poll `CheckCliAuthCommand` against a login that was told to write
 *  DIRECTLY into `authEnv`'s isolated dir, until it reports authenticated,
 *  the deadline passes, or `isCancelled` reports true.
 *
 *  Used by EVERY oauth-class provider as of 2026-08-31 — Claude included. It
 *  was previously non-Claude only, because Claude's terminal login was pointed
 *  at the user's global `~/.claude` and detected via a copy-back
 *  (`pollForGlobalLoginSeed`); that path was a per-channel-isolation bypass and
 *  is gone. See docs/analysis/ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31.md.
 *
 *  Checks BEFORE the first sleep: the credential can already be present the
 *  moment the terminal closes (or the user may have completed the login while
 *  the previous tier was still unwinding), and sleeping first added a
 *  guaranteed `pollMs` of dead latency to the common fast path. */
async function pollForCliAuthReady(
    cliPath: string,
    authCheckArgs: string[],
    authEnv: Record<string, string>,
    isCancelled: () => boolean,
    opts: { pollMs?: number; timeoutMs?: number; terminalClosed?: () => Promise<boolean> } = {},
): Promise<CliAuthWait> {
    const pollMs = opts.pollMs ?? 5_000;
    const timeoutMs = opts.timeoutMs ?? 5 * 60 * 1_000;
    const deadline = performance.now() + timeoutMs;
    let first = true;
    let closed = false;
    while (performance.now() < deadline) {
        if (isCancelled()) return "timeout";
        // Check-then-sleep (not sleep-then-check) — see the doc comment. The sleep is in one-second steps so a
        // terminal the person closes ends the wait within a second, not at the next check.
        if (!first && !closed) {
            const until = performance.now() + pollMs;
            while (!closed && performance.now() < until) {
                await sleep(Math.min(1_000, until - performance.now()));
                if (isCancelled()) return "timeout";
                closed = (await opts.terminalClosed?.()) ?? false;
            }
        }
        first = false;
        try {
            const result = await RpcApi.CheckCliAuthCommand(
                TabRpcClient,
                { cli_path: cliPath, auth_check_args: authCheckArgs, auth_env: authEnv },
                { timeout: 10000 },
            );
            if (result.authenticated) return "ready";
        } catch {
            // keep polling on transient RPC errors
        }
        // One check after the window closed: a sign-in finished in its last second still counts.
        if (closed) return "closed";
    }
    return "timeout";
}

/** How a wait on a CLI's sign-in ended: it signed in, the terminal it ran in was closed first, or time ran out. */
type CliAuthWait = "ready" | "closed" | "timeout";

/** Waits for the CLI to report a sign-in, or for the person to close the terminal it is running in. */
function waitForTerminalSignIn(p: RunProviderLoginParams, env: Record<string, string>, isCancelled: () => boolean, terminal?: number): Promise<CliAuthWait> {
    // Only a CLI that keeps its own login: an OAuth provider with no check command (Grok, Muse) is asked through its credential file.
    if (p.provider.authCheckCommand.length === 0 && p.provider.authType === "cli-managed") return waitForWizardEnd(isCancelled, terminal);
    return pollForCliAuthReady(p.cliPath, p.provider.authCheckCommand, env, isCancelled, { terminalClosed: () => signInTerminalClosed(terminal) });
}

/** A sign-in with no status command (Hermes: `hermes setup`, a wizard in a terminal) is over when its terminal is closed: the
 *  wizard's own end is the only signal there is, and the message the login then sends again shows whether it took. Without the
 *  terminal's number (an older host) nothing can be watched. */
async function waitForWizardEnd(isCancelled: () => boolean, terminal?: number): Promise<CliAuthWait> {
    const deadline = performance.now() + 5 * 60 * 1_000;
    while (terminal !== undefined && performance.now() < deadline && !isCancelled()) {
        if (await signInTerminalClosed(terminal)) return "ready";
        await sleep(1_000);
    }
    return "timeout";
}

/** How a terminal sign-in ended: `signedIn` when the CLI said so, else closed or out of time. */
function terminalOutcome(wait: CliAuthWait, signedIn: ProviderLoginOutcome = "terminal-success"): ProviderLoginOutcome {
    if (wait === "ready") return signedIn;
    return wait === "closed" ? "terminal-closed" : "terminal-timeout";
}

/** What a closed-and-ready terminal sign-in of a CLI that keeps its own login means: its own check passed, or (no status
 *  command, Hermes' wizard) only that the wizard ended. */
function cliSignedInOutcome(provider: { authCheckCommand: string[] }): ProviderLoginOutcome {
    return provider.authCheckCommand.length > 0 ? "terminal-cli-signed-in" : "terminal-wizard-ended";
}

/** Whether the host says the sign-in terminal (the number `openTerminal` answered) was closed. Unknown (an older host,
 *  srv's own login) is not closed. */
async function signInTerminalClosed(terminal?: number): Promise<boolean> {
    try {
        return (await loginBackend().status(terminal)).terminal_open === false;
    } catch {
        return false;
    }
}

/** Ceiling on the awaited in-app login session (`awaitTier1Completion`).
 *  Matches the 5-minute window every other completion poll in this file
 *  uses, and deliberately sits BELOW the host's own login-child reap
 *  backstop (cli_login.rs's LOGIN_REAP_TIMEOUT_SECS, 6 min) so this poll —
 *  which also reaps on its way out — always wins the normal cases and the
 *  host backstop only covers a vanished frontend driver. The spec's "no
 *  fixed window, session lives as long as the panel is open" ideal (§3.1)
 *  would need that host backstop lifted/refreshed first; until then a
 *  bounded window that the caller can renew (by retrying) is the honest
 *  contract. */
const INAPP_COMPLETION_TIMEOUT_MS = 5 * 60 * 1_000;

/** How long a login that was handed its code is given to finish before it counts as stuck after the code. The
 *  CLI exchanges a code in a second or two; this leaves room for a slow network. */
const CODE_SETTLE_MS = 20 * 1_000;

/** Completion detector for the awaited in-app login session
 *  (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.1): the login is done
 *  when the spawned login child has EXITED, credential material exists in
 *  the isolated dir (probed via the CLI's own auth-check command, same as
 *  `pollForCliAuthReady`), AND either that credential is the one THIS
 *  attempt wrote (`credential_changed`, host-tracked against a baseline
 *  captured before spawn) OR the account genuinely wasn't authenticated
 *  before this attempt started (`initialAuthed`, captured up front here).
 *  Why the OR, not just `credential_changed` alone (reagent P1 on PR #2410,
 *  second round): `credential_changed` is FILE-based
 *  (`cli_login_cred_baseline`'s mtime check), but on macOS the Claude CLI
 *  can update credentials in the Keychain ("Claude Safe Storage") without
 *  ever touching `.credentials.json` — the exact case
 *  `cli_handlers.rs`'s own auth-check (its `COMMAND_CHECK_CLI_AUTH`
 *  handler) already has to special-case.
 *  Requiring `credential_changed` unconditionally made EVERY macOS Claude
 *  login report `inapp-timeout` even on success, since the file the
 *  baseline watches simply never appears. `initialAuthed` recovers the
 *  common case (fresh mint / first-ever login: not authenticated before,
 *  authenticated after — real evidence regardless of storage mechanism)
 *  without needing macOS Keychain-diffing. The narrower case both checks
 *  still miss — a macOS RECONNECT into an account whose Keychain entry
 *  already looked valid before this attempt — degrades to the pre-fix
 *  behavior (child-exit + authed alone) rather than a regression; closing
 *  it fully needs Keychain change-detection, tracked as a follow-up.
 *  Child exit is observed via `getCliLoginStatus` (the generation-guarded
 *  host-side active flag + credential-mtime baseline); when the child is
 *  gone but completion isn't confirmed yet, a couple of grace re-checks
 *  cover the exit-vs-credential-write race before failing fast instead of
 *  burning the full window on a login that already died.
 *
 *  `superseded` (codex P2 on PR #2410): the host's `cli_login_*` state is a
 *  SINGLE global slot, not one per caller. If a different surface starts a
 *  newer login while this poll is still running, the host's generation
 *  counter advances and `active`/`credential_changed` from here on describe
 *  the NEWER child, not this poll's own. `myGeneration` is captured
 *  up-front (before the first poll delay — reagent P2, second round: a
 *  post-sleep capture left a window where a supersede during that FIRST
 *  sleep would be attributed to us) and this function stops trusting
 *  `active`/`credential_changed` the moment a later read disagrees — the
 *  caller must NOT call `cancelCliLogin()` in that case (it would kill the
 *  newer, unrelated login instead of reaping this one, which is already
 *  gone). */
async function pollForInAppLoginCompletion(
    cliPath: string,
    authCheckArgs: string[],
    authEnv: Record<string, string>,
    isCancelled: () => boolean,
    opts: { pollMs?: number; timeoutMs?: number } = {},
): Promise<{ completed: boolean; superseded: boolean; ended?: boolean; notStored?: NotStoredWhy }> {
    const pollMs = opts.pollMs ?? 2_000;
    const timeoutMs = opts.timeoutMs ?? INAPP_COMPLETION_TIMEOUT_MS;
    const deadline = performance.now() + timeoutMs;
    let exitGraceChecksLeft = 2;

    if (isCancelled()) return { completed: false, superseded: false };
    let myGeneration: number | undefined;
    try {
        myGeneration = (await loginBackend().status()).generation;
    } catch {
        // Fall through — the in-loop read below will try again; a missed
        // upfront capture just means supersede-detection starts one tick
        // later, same as the pre-this-fix behavior.
    }
    let initialAuthed = false;
    try {
        const result = await RpcApi.CheckCliAuthCommand(
            TabRpcClient,
            { cli_path: cliPath, auth_check_args: authCheckArgs, auth_env: authEnv },
            { timeout: 10000 },
        );
        initialAuthed = !!result.authenticated;
        // Before the person does the whole flow: a sign-in that could not be kept is not worth starting.
        const why = whyFromStoreProblem(result.store_problem);
        if (why) return await notStoredOutcome(why, myGeneration);
    } catch {
        // Treat as "wasn't authenticated" — the safer default for the OR
        // condition below (fresh mints, the common case, correctly report
        // false here anyway; erring this way just narrows the acceptance
        // window rather than widening it).
    }

    while (performance.now() < deadline) {
        if (isCancelled()) return { completed: false, superseded: false };
        await sleep(pollMs);
        if (isCancelled()) return { completed: false, superseded: false };
        let childActive = true;
        let credentialChanged = true;
        try {
            const status = await loginBackend().status();
            if (myGeneration === undefined) {
                myGeneration = status.generation;
            } else if (status.generation !== myGeneration) {
                // A different surface's login superseded ours — the host
                // state we'd read from here on belongs to that newer
                // attempt, not this one. Stop; the caller must not reap it.
                return { completed: false, superseded: true };
            }
            childActive = status.active;
            credentialChanged = status.credential_changed;
        } catch {
            // Treat as still-active on transient IPC errors — erring toward
            // "keep waiting" can cost one more poll tick; erring toward
            // "exited" could fail a login that's still in progress.
        }
        let authed = false;
        try {
            const result = await RpcApi.CheckCliAuthCommand(
                TabRpcClient,
                { cli_path: cliPath, auth_check_args: authCheckArgs, auth_env: authEnv },
                { timeout: 10000 },
            );
            authed = !!result.authenticated;
            const why = whyFromStoreProblem(result.store_problem);
            if (why) return await notStoredOutcome(why, myGeneration);
        } catch {
            // keep polling on transient RPC errors
        }
        const delivered = codeDeliveredAt();
        if (childActive && !authed && delivered !== null && Date.now() - delivered >= CODE_SETTLE_MS) {
            return await notStoredOutcome("unfinished", myGeneration);
        }
        if (!childActive) {
            if (authed && (credentialChanged || !initialAuthed)) return { completed: true, superseded: false };
            // The child is gone and no credential landed: it ended, it did not time out.
            if (exitGraceChecksLeft-- <= 0) return { completed: false, superseded: false, ended: true };
        }
    }
    return { completed: false, superseded: false };
}

/**
 * A login that could not be kept, unless another surface's login took over while the check was away: then it is
 * not ours to report, and the caller must not reap the newer one.
 */
async function notStoredOutcome(
    why: NotStoredWhy,
    myGeneration: number | undefined,
): Promise<{ completed: boolean; superseded: boolean; notStored?: NotStoredWhy }> {
    const now = await loginBackend()
        .status()
        .then((s) => s.generation)
        .catch(() => undefined);
    if (myGeneration !== undefined && now !== undefined && now !== myGeneration) {
        return { completed: false, superseded: true };
    }
    return { completed: false, superseded: false, notStored: why };
}

/** Why an awaited in-app login ended without a credential. */
function inAppFailure(ended?: boolean, notStored?: NotStoredWhy): ProviderLoginOutcome {
    if (notStored) return notStored === "no-keychain" ? "inapp-no-keychain" : "inapp-unfinished";
    return ended ? "inapp-ended" : "inapp-timeout";
}

/** A container agent's sign-in that gave no link has no terminal of this computer to fall back to: the host's CLI is not the agent's. */
async function endContainerSignIn(): Promise<ProviderLoginOutcome> {
    await loginBackend().cancel().catch(() => {});
    return "inapp-ended";
}

export async function runProviderLogin(p: RunProviderLoginParams): Promise<ProviderLoginOutcome> {
    // Mint the account dir ONCE, up front — before ANY tier runs — for
    // EVERY oauth-class provider, not just Claude. Account minting itself
    // (ensureAccountDir / persistSeededAccount) has always been
    // provider-agnostic; the backend RPC it calls (identity.ensureaccountdir)
    // already gates on the real oauth-class check (resolver::provider_class),
    // so a non-oauth-class id reaching this function just gets `null` back
    // here. existingAccountId threads through so a Reconnect (not a fresh
    // Connect) refreshes the SAME account's dir.
    //
    // reagent P0 (#2260, then #2263 for gemini/copilot specifically): a
    // prior version only minted for tiers 2/3, gated on
    // `provider.id === "claude"`. That meant ANY provider whose tier 1
    // (headless URL-capture) actually succeeds — not `requiresLoginTty`,
    // so not claude/openclaw, but plausibly gemini/copilot — returned
    // "opened" without ever minting an account or pointing the login at an
    // isolated dir. Once gemini/copilot became oauth-class (#2263), a
    // successful tier-1 login for them landed in a NON-isolated dir with no
    // IdentityAccount behind it, and the resolver's unconditional spawn
    // gate then permanently blocked the agent on its next spawn — "Login
    // successful" for a login that could never actually be used again.
    //
    // Minting now happens before tier 1, and every tier's authEnv is
    // pointed at the SAME isolated dir. Tier 1 doesn't confirm completion
    // itself (unlike tiers 2/3) — it returns "opened" immediately by
    // design, so its caller can show the auth-url box and poll at its own
    // pace. Persisting the account row before that confirmation would be
    // premature (nothing has actually logged in yet), so tier 1 only fires
    // `onAccountRegistered` with the minted (not-yet-persisted) account —
    // a caller that does its own completion polling for the "opened" case
    // (login-and-confirm.ts) is responsible for calling the exported
    // `persistAndLinkAccount` once ITS OWN poll confirms success.
    const minted = mintsAccountDir(p.provider.id, p) ? await ensureAccountDir(p.provider.id, p.log, p.existingAccountId) : null;
    const authEnvForTiers = minted
        ? withAccountEnv(p.provider.id, { ...p.authEnv, [p.provider.authConfigDirEnvVar]: minted.dir }, p.provider.authConfigDirEnvVar)
        : p.authEnv;

    if (!p.skipTier1) {
        const tier1 = await forceProviderLogin({ ...p, authEnv: authEnvForTiers });
        // Another surface's login holds the slot now: leave it alone (no
        // cancel, no fallback), as the awaited path does when superseded.
        if (tier1 === "superseded") return "inapp-timeout";
        if (tier1 !== "opened") {
            if (p.containerBlockId) return endContainerSignIn();
            if (!p.allowTerminalFallback) {
                await loginBackend().cancel().catch(() => {});
                return "browser-unavailable";
            }
        }
        if (tier1 === "opened") {
            if (!(p.awaitTier1Completion && minted)) {
                // Default contract: return immediately; the caller shows the
                // auth-url box and runs its own completion poll +
                // persistAndLinkAccount (see the tier-1 doc comment above).
                // Also the fallback when the dir mint failed (minted null) —
                // with no isolated dir there's nothing to poll or persist
                // against, so the legacy contract is all we can offer.
                if (minted) p.onAccountRegistered?.(minted.accountId, minted.dir);
                return "opened";
            }
            // Awaited in-app session (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md
            // §3.1): the URL is captured and surfaced (forceProviderLogin
            // already called setAuthUrl + opened a browser); the login child
            // is alive host-side, either auto-detecting the browser authorize
            // itself (the happy path for Claude 2.1.198+) or waiting for a
            // pasted code delivered via setProviderAuth. Stay here until the
            // child exits and the credential lands in the minted dir.
            p.onTierChange?.({
                tier: "inapp-waiting",
                deadlineMs: Date.now() + INAPP_COMPLETION_TIMEOUT_MS,
            });
            const isCancelled = p.isCancelled ?? (() => false);
            const { completed, superseded, ended, notStored } = await pollForInAppLoginCompletion(
                p.cliPath,
                p.provider.authCheckCommand,
                authEnvForTiers,
                isCancelled,
            );
            // Reap the login child on every exit path THIS ATTEMPT OWNS —
            // idempotent and host-side (a no-op when the child already
            // self-exited, the normal success case). On timeout/cancel this
            // is what actually kills the abandoned child instead of leaving
            // it to the host's 6-minute backstop. Skipped when superseded:
            // the host's single global login slot now holds a DIFFERENT
            // (newer) attempt from another surface — calling this would
            // kill that unrelated login instead of reaping our own, which
            // is already gone (codex P2 on PR #2410).
            if (!superseded) {
                await loginBackend().cancel().catch(() => {});
            }
            if (!completed) return inAppFailure(ended, notStored);
            // Same persist + one-retry + loud-error contract as tiers 2/3
            // below (reagent P2 / REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_
            // WORKING_2026_07_27.md): the credential is genuinely on disk, so
            // a persist failure is bookkeeping, not auth — return
            // "inapp-success" regardless and let callers gate their success
            // messaging on whether onAccountRegistered fired, exactly like
            // the terminal-success contract.
            let persisted = await persistSeededAccount(p.provider.id, minted.accountId, minted.dir, p.log);
            if (!persisted) {
                p.log("auth", "account registration failed — retrying once…", "warn");
                persisted = await persistSeededAccount(p.provider.id, minted.accountId, minted.dir, p.log);
            }
            if (persisted) {
                p.onAccountRegistered?.(minted.accountId, minted.dir);
                await finalizeAccount(p, minted.accountId, minted.dir);
            } else {
                p.log(
                    "auth",
                    "your login succeeded, but AgentMux couldn't save the account record — it may still show as not logged in; try again in a moment",
                    "error",
                );
            }
            return "inapp-success";
        }
    }

    if (!p.allowTerminalFallback) {
        await loginBackend().cancel().catch(() => {});
        return "browser-unavailable";
    }

    // Tier 1's login CLI child (piped/PTY, spawned by forceProviderLogin's
    // getApi().runCliLogin) is left running/abandoned when it doesn't
    // produce a URL within its own timeout — cancel it before tier 3
    // potentially spawn a second, concurrent login CLI process against the
    // same config dir. cancelCliLogin is idempotent and host-side (safe to
    // call even if nothing is running — see useAgentControllerStatus.ts's
    // and launch-flow.ts's existing best-effort uses of the same call).
    await loginBackend().cancel().catch(() => {});
    // Whatever the caller displayed for tier 1 (a URL-capture countdown, or
    // nothing if skipTier1) is stale now — tier 3 from here can run for
    // up to 5 more minutes with zero further signal otherwise.
    p.onTierChange?.({ tier: "fallback" });

    // TIER 2 REMOVED 2026-08-31 — this was the Claude-only "seed from global"
    // step: if the user already had a valid login in their personal
    // `~/.claude`, copy it into the minted isolated dir and register an account
    // from it, with no browser and no user action.
    //
    // It defeated per-channel isolation by construction — a fresh channel
    // silently acquired the operator's personal credential and reported a
    // successful "login" that never happened in that channel. See
    // `docs/analysis/ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31.md` #3.
    // Tier 1 (in-app) → tier 3 (terminal) is now the whole ladder, and tier 3
    // treats Claude exactly like every other oauth provider.

    p.log("auth", "opening the Sign in pane for a fresh login…");

    const terminalEnv: Record<string, string> = { ...companionCliEnv(p.provider.id, p.cliPath), ...p.authEnv };
    if (minted) {
        // UNIFIED 2026-08-31 — every oauth-class provider, Claude included,
        // logs in DIRECTLY into its isolated dir by keeping the config-dir env
        // var pointed at it, and detects completion by asking the CLI itself.
        //
        // Claude used to be the sole exception: its env var was STRIPPED so the
        // login landed in the user's global `~/.claude`, then
        // `seed_provider_auth_from_global` copied it inward. That copy-back was
        // one of the per-channel-isolation bypasses (
        // `docs/analysis/ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31.md` #3)
        // and is gone. The only stated reason for the special case was that
        // "only Claude has a seed-from-global capability to fall back on" — a
        // convenience, not a constraint: the `claude` CLI honours
        // `CLAUDE_CONFIG_DIR` exactly like every other provider honours its own.
        Object.assign(terminalEnv, withAccountEnv(p.provider.id, { ...terminalEnv, [p.provider.authConfigDirEnvVar]: minted.dir }, p.provider.authConfigDirEnvVar));
    }

    let terminal: number | undefined;
    try {
        terminal = await loginBackend().openTerminal(p.cliPath, accountLoginArgs(p.provider.id, p.provider.authLoginCommand, terminalEnv, p.provider.authConfigDirEnvVar), terminalEnv);
    } catch (err: any) {
        p.log("auth", `couldn't open a terminal for login: ${err?.message ?? String(err)}`, "error");
        return "terminal-unavailable";
    }
    p.log("auth", "the Sign in pane opened — complete the login there");
    // Matches pollForCliAuthReady's own default timeoutMs below (the call passes no custom one) — if that default ever changes, this display value
    // must move with it. It used to name a second sibling,
    // pollForGlobalLoginSeed, which was deleted with the seed-from-global path
    // 2026-08-31; there is one poll here now, not two.
    p.onTierChange?.({ tier: "polling", deadlineMs: Date.now() + 5 * 60 * 1_000 });

    const isCancelled = p.isCancelled ?? (() => false);
    if (minted) {
        // One completion strategy for every provider now (see terminalEnv
        // above): ask the CLI whether it's authenticated IN THE ISOLATED DIR.
        const wait = await waitForTerminalSignIn(p, terminalEnv, isCancelled, terminal);
        if (wait !== "ready") return terminalOutcome(wait);
    } else if (p.provider.authType === "cli-managed" && (p.provider.authCheckCommand.length > 0 || p.provider.requiresLoginTty)) {
        // The CLI keeps its own login (Pi): ask it, in the env the terminal
        // got, and there is no account to save. One with no status command (Hermes' wizard) is over when its terminal closes.
        return terminalOutcome(await waitForTerminalSignIn(p, terminalEnv, isCancelled, terminal), cliSignedInOutcome(p.provider));
    } else {
        // Not oauth-class (or the dir mint itself failed) — nothing to poll
        // for and nothing to persist; the terminal opened, but there's no
        // way to detect or register a completed login for this call.
        return "terminal-timeout";
    }

    if (minted) {
        // One-retry safety net (reagent P2) — a
        // transient persist hiccup shouldn't report a false "Login
        // successful" for a credential that's genuinely sitting on disk and
        // valid. Without EITHER the retry or the loud error below, a persist
        // failure here used to be invisible: this function still returned
        // "terminal-success" unconditionally, so every caller displayed
        // "Login successful" while no IdentityAccount ever existed — the
        // very next spawn hit the resolver's spawn gate and errored "not
        // logged in" (REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_WORKING_2026_07_27.md).
        let persisted = await persistSeededAccount(p.provider.id, minted.accountId, minted.dir, p.log);
        if (!persisted) {
            p.log("auth", "account registration failed — retrying once…", "warn");
            persisted = await persistSeededAccount(p.provider.id, minted.accountId, minted.dir, p.log);
        }
        if (persisted) {
            p.onAccountRegistered?.(minted.accountId, minted.dir);
            await finalizeAccount(p, minted.accountId, minted.dir);
        } else {
            // Deliberately does NOT change the return value — callers gate
            // their own "Login successful" messaging on whether
            // onAccountRegistered fired (it didn't), not on this string
            // alone. See logInAndConfirm (login-and-confirm.ts), which maps
            // a missing account to "save-failed".
            p.log(
                "auth",
                "your login succeeded, but AgentMux couldn't save the account record — it may still show as not logged in; try again in a moment",
                "error",
            );
        }
    }
    return "terminal-success";
}
