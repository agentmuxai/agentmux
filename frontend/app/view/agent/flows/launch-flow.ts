// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * launch-flow — the full agent launch sequence extracted from agent-view.tsx.
 *
 * Step 2 of docs/specs/SPEC_AGENT_VIEW_MODULARIZATION_2026_04_13.md.
 *
 * Phases:
 *   0. Container agents require a container runtime (docker/podman/…).
 *      Skipped for host agents.
 *   1. CLI detection/installation — resolve the provider's cli_command, with
 *      optional npm install if not found and pinnedVersion is set. Subscribes
 *      to `install_progress` events so the caller's log sink sees each npm
 *      line as it happens.
 *   2. Auth check — calls the provider's check-auth command. If unauthenticated,
 *      this does NOT open a browser/terminal on its own — it posts a visible
 *      notification explaining that a login is needed and returns
 *      "auth_failed" immediately. The user must click the resulting "Log in"
 *      affordance (wired to `relogin()`) to actually trigger a login attempt.
 *      A login opening with no prior user action was the exact bug this
 *      changed to fix — see docs/specs/SPEC_AGENT_PANE_AUTH_NOTIFICATIONS_2026_07_26.md.
 *   3. Controller registration — ControllerResync on the tab, read status, set
 *      the resulting `resumed-ready`/`fresh-ready` phase (or, if the resync
 *      itself failed, post an honest warning instead of a false all-clear —
 *      see `resyncFailed` below) depending on whether there's a prior turn.
 *      No transcript notification for the plain resumed/fresh case — that
 *      used to post "Resumed…"/"Ready…" via `notify`, but it narrated
 *      nothing the user couldn't already see and rendered indistinguishably
 *      from the agent's own words; removed per the same "no artificial
 *      messages mixed into transcript content" rule as #2420/6191a1928.
 *
 * The caller provides a log sink and a phase/notify callback. All other
 * state is derived from the block_id + provider definition. The provider
 * steps (resolve the CLI, find the linked account, check auth, register the
 * controller) are shared with the pane's login actions in
 * login-and-confirm.ts and register-controller.ts.
 *
 * Return values:
 *   - "success"     — controller registered, ready for user input
 *   - "auth_failed" — not authenticated; the caller must show a "Log in" affordance
 *                     (wired to `relogin()`) — this function never attempts a login itself
 *   - "fatal"       — CLI missing, docker missing, provider unknown (retry won't help)
 */

import { placeText } from "@/app/deeplinks/place-markup";
import { translateError } from "@/app/errors/translate";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { serverCapIs } from "@/app/store/server-caps";
import { ensureCapability, getCapability } from "@/app/store/toolchain-capabilities";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import * as MOS from "@/app/store/mos";
import { blockEnv } from "@/app/store/block-meta";
import type { LaunchPhase } from "../../../agent-model/launch-phase";
import { checkCliAuth, linkedAccountFor, resolveProviderCli } from "./login-and-confirm";
import type { CheckCliAuthResult } from "@/types/rpc/CheckCliAuthResult";
import { isKeyAccount } from "../failure/key-accounts";
import { keyServiceLabel } from "./login-key-label";
import { usesOwnModelServer } from "../providers/vendor-env";
import { registerController } from "./register-controller";
import { markLaunchBlockedOnSignIn } from "./launch-blocked";
import { withAccountEnv } from "./agy-account";
import { geminiCheckEnv } from "./gemini-sign-in";
import type { ProviderDefinition } from "../providers";

import type { LogFn } from "../../../agent-model/types";
import type { ResolveCliResult } from "@/app/store/rpc-api";
import { markAgentOpen } from "../open-trace";

import type { BlockControllerRuntimeStatus } from "@/types/rpc/BlockControllerRuntimeStatus";
import { isContainerAgentMode } from "@/util/runtime-kind";
import { getCliCatalogEntry } from "../defaults/cli-catalog";
import { explainsItself } from "../failure/refused-message";
interface LaunchFlowOptions {
    blockId: string;
    provider: ProviderDefinition | undefined;
    log: LogFn;
    /** Reports which phase of the flow is currently running, so the caller
     *  can show a specific status (and, for phases carrying a deadline, a
     *  "waiting on X, up to Ys" label) instead of a generic spinner. See
     *  launch-phase.ts. Optional so existing callers/tests are unaffected. */
    setLaunchPhase?: (phase: LaunchPhase | null) => void;
    /** The provider's auth env, or the lookup still in flight: the flow runs its own lookups beside it. */
    authEnv?: Record<string, string> | Promise<Record<string, string> | undefined>;
    /** Posts a permanent, visible line into the pane's conversation — for
     *  anything that isn't a login *success* (the hook's `onLoginSuccess`) but
     *  still shouldn't be silent: a warning before an automatic relogin
     *  attempt, or the end-of-mount "ready"/"resumed" summary. See
     *  docs/specs/SPEC_AGENT_PANE_AUTH_NOTIFICATIONS_2026_07_26.md.
     *  `kind: "sign-in"` marks the line that says the user must sign in, which a later
     *  sign-in (a login or an account bound) answers in the transcript. */
    onNotify?: (text: string, style: "info" | "warning", kind?: "sign-in") => void;
    /**
     * Returns the pane's current `{rows, cols}` (or undefined if not laid out
     * yet). Used to seed the PTY size on the Phase-3 resync so the agent CLI is
     * born at the right width, avoiding the post-spawn resize race. See
     * AGENT_PANE_PTY_RESIZE_RACE_2026_06_16.
     */
    getInitialTermSize?: () => { rows: number; cols: number } | undefined;
    /**
     * Called once Phase 3's `GetControllerStatus` resolves, with the raw
     * runtime status — previously this result was only ever logged. Used
     * to seed `TurnPhase` from `rts.turn_active` at mount instead of the
     * hardcoded `Idle` default. See
     * docs/specs/REPORT_AGENT_PANE_STATE_RECONCILIATION_2026_07_07.md
     * Finding 1.
     */
    onControllerStatus?: (rts: BlockControllerRuntimeStatus) => void;
    /**
     * Reports whether Phase 2's auth check actually PROVED the CLI is
     * authenticated (`authResult.authenticated === true`) versus proceeding
     * on an unconfirmed check (the RPC itself threw or timed out — logged
     * as "authentication status unknown — will attempt anyway" and NOT
     * treated as `auth_failed`, since a transient check failure shouldn't
     * block launch). Without this, "success" alone is ambiguous: it means
     * "controller registered, ready for input" (see LaunchFlowResult's own
     * doc comment) and is returned identically whether or not login was
     * ever actually confirmed — a caller that maps every "success" straight
     * to `authStatus: "authenticated"` shows a false green "Logged in" tag
     * for a credential that was never checked (reagent/codex P2 on
     * PR #2318). Not called at all on the `auth_failed`/`fatal` paths —
     * those already have their own explicit outcome.
     */
    onAuthCheckResult?: (confirmed: boolean) => void;
    /** The launch stopped because the linked key was rejected: no controller was registered. */
    onStoppedOnKey?: () => void;
}

type LaunchFlowResult = "success" | "auth_failed" | "fatal";

/** What the activity log says an install will do if the CLI is missing. */
function plannedInstallLine(provider: Pick<ProviderDefinition, "id" | "npmPackage" | "managedInstall" | "pinnedVersion">): string {
    return provider.managedInstall
        ? `if not found locally, will download ${provider.id} ${provider.pinnedVersion} (this may take a minute)...`
        : `if not found locally, will install ${provider.npmPackage}@${provider.pinnedVersion} via npm (this may take 1-2 minutes)...`;
}

/** The agent's bound account and that account's own auth dir, when it has one. Best-effort: a failed lookup means the generic dir. */
export async function boundAccountDir(agentDefinitionId: string, providerId: string): Promise<{ accountId?: string; dir?: string; key?: boolean; keyValid?: boolean; keyService?: string }> {
    const accountId = await linkedAccountFor(agentDefinitionId, providerId, true);
    if (!accountId) return {};
    try {
        const account = await RpcApi.GetIdentityAccountCommand(TabRpcClient, { id: accountId });
        // An API key signs in nowhere: the gateway carries it, so the CLI's own sign-in is not what is checked.
        // `key: true` means the bound account is an API key (no CLI login check applies).
        // `keyValid: true` means the key is working or unchecked ("valid" / "unknown"); false means known invalid or expired ("invalid" / "expired").
        if (isKeyAccount(account)) {
            const valid = account?.status !== "invalid" && account?.status !== "expired";
            return { accountId, key: true, keyValid: valid, keyService: account.provider };
        }
        if (account?.secret_ref?.backend === "oauth_config_dir" && account.secret_ref.dir) {
            return { accountId, dir: account.secret_ref.dir };
        }
    } catch {
        // Best-effort — fall back to the generic auth dir if this lookup fails.
    }
    return { accountId };
}

/** How many times a container agent's launch asks whether the container runtime is up, and the wait between asks. */
export const RUNTIME_CHECK_ATTEMPTS = 2;
export const RUNTIME_CHECK_RETRY_MS = 2000;

/**
 * Whether the container runtime is up, for a container agent's launch (`containerRuntimeMissing` acts on it). A probe that got no answer is not a "no": a
 * restart that re-creates the containers keeps the daemon busy for longer than the probe's timeout, and a "no" there
 * would end as fatal the launch of a container agent that was only slow to answer. So an unanswered probe is
 * asked again, and after the last attempt it is `unknown`, which the launch goes on from (the backend starts the
 * container with the first message and says so if it cannot). Only the daemon's own "not available" is `missing`.
 */
async function probeContainerRuntime(log: LogFn): Promise<"available" | "missing" | "unknown"> {
    for (let attempt = 1; attempt <= RUNTIME_CHECK_ATTEMPTS; attempt++) {
        await ensureCapability("docker", { force: true });
        const docker = getCapability("docker");
        if (docker.status === "available") return "available";
        if (!docker.probeFailed) return "missing";
        log("docker", `container runtime check ${attempt} of ${RUNTIME_CHECK_ATTEMPTS} got no answer`, "warn");
        if (attempt < RUNTIME_CHECK_ATTEMPTS) await new Promise((resolve) => setTimeout(resolve, RUNTIME_CHECK_RETRY_MS));
    }
    return "unknown";
}

/** Phase 0 for a container agent: true when the launch must stop (the runtime is missing), after saying so. */
async function containerRuntimeMissing(log: LogFn, setPhase: (phase: LaunchPhase | null) => void, notify: NonNullable<LaunchFlowOptions["onNotify"]>): Promise<boolean> {
    const docker = await probeContainerRuntime(log);
    if (docker === "available") {
        log("docker", "container runtime available");
        return false;
    }
    if (docker === "unknown") {
        log("docker", "could not confirm the container runtime in time; continuing, the first message will start the container", "warn");
        return false;
    }
    log("docker", "Container runtime not found", "error");
    const cloud = serverCapIs("container.agents", "no");
    const why = cloud
        ? "A cloud workspace can't run container agents. A new agent made here runs in the workspace itself."
        : "Container agents require a compatible container runtime (e.g. Docker) to run.";
    log("docker", why, "error");
    // The launch log is not shown, so the pane is told too.
    notify(cloud ? why : "This agent runs in a container, and Docker or Podman isn't running. Start it, then send your message.", "warning");
    setPhase({ kind: "failed", reason: "container runtime not found" });
    return true;
}

/** Phase 1's request: say what is about to happen, listen for install progress, and send ResolveCli. */
function beginCliResolve(
    blockId: string,
    provider: ProviderDefinition,
    log: LogFn,
): { done: Promise<ResolveCliResult>; unsubscribe: () => void } {
    log("cli", `checking for ${provider.cliCommand}...`);
    if (provider.pinnedVersion) {
        log("cli", plannedInstallLine(provider));
    }
    // Subscribe to install progress events — backend streams npm/installer output line-by-line
    const unsubscribe = onMuxEvent(
        WpsEvent.InstallProgress,
        ({ message }) => {
            if (message) log("install", message);
        },
        MOS.makeORef("block", blockId),
    );
    markAgentOpen(blockId, "cli_sent");
    const done = resolveProviderCli(provider, blockId);
    // The answer's arrival is marked here, not where the flow consumes it after the other lookups, so `cli_sent`
    // to `cli` is the request's own time. A failure that lands first is handled here so it can't read as unhandled.
    done.then((result) => markAgentOpen(blockId, "cli", { cli_source: result.source }), () => {});
    return { done, unsubscribe };
}

/** Whether the agent is set to a model route: srv writes the choice under the agent (`model_gateway/launch.rs`). */
async function onModelRoute(agentDefinitionId: string | undefined): Promise<boolean> {
    if (!agentDefinitionId) return false;
    try {
        const saved = await RpcApi.GetAgentContentCommand(TabRpcClient, { agent_id: agentDefinitionId, content_type: "agent:model_route" });
        return !!saved?.content;
    } catch {
        return false;
    }
}

/**
 * Stands in for the CLI's own sign-in check when the launch uses no sign-in: a bound key, a model route (the route's
 * key answers, and srv's own launch gate lets the agent through), or Claude Code pointed at its own model server
 * (srv takes the Claude sign-in out of such a spawn).
 */
function noSignInResult(provider: ProviderDefinition, blockId: string, onKey: boolean, onRoute: boolean): CheckCliAuthResult | undefined {
    const own = usesOwnModelServer(provider.baseUrlEnvVar, blockEnv(blockId));
    const method = own ? "own model server" : onKey ? "api key" : onRoute ? "model route" : undefined;
    return method ? { authenticated: true, email: null, auth_method: method } as CheckCliAuthResult : undefined;
}

// The routes a person can set by hand in an Antigravity CLI agent's environment. srv's sign-in check (`agy_signin`) searches
// for a sign-in only when none of them is set, so the check is sent the ones this agent has (and no other variable of it).
const AGY_ROUTE_VARS = ["GEMINI_API_KEY", "AGY_ADC_AUTH", "GOOGLE_CLOUD_PROJECT", "AGY_VERTEX_CREDENTIALS_ENTRY"];

function authCheckEnv(provider: ProviderDefinition, blockId: string, authEnv: Record<string, string> | undefined) {
    if (provider.id === "gemini") return geminiCheckEnv(blockId, authEnv);
    if (provider.id !== "agy") return authEnv;
    const env = blockEnv(blockId);
    return { ...Object.fromEntries(AGY_ROUTE_VARS.filter((name) => env[name]?.trim()).map((name) => [name, env[name]])), ...authEnv };
}

/** A container agent of a harness with no container build (the catalog's `containerSupported: false`) is refused here, before any
 *  sign-in prompt: signing in could never make it run, and a "Log in" prompt would swallow the message that srv answers with this
 *  same line (`native_only_message`). */
function refusedForContainer(provider: ProviderDefinition, agentMode: string, log: LogFn, setPhase: (p: LaunchPhase | null) => void, notify: NonNullable<LaunchFlowOptions["onNotify"]>): boolean {
    if (!isContainerAgentMode(agentMode) || getCliCatalogEntry(provider.id)?.containerSupported !== false) return false;
    const why = `${provider.displayName} can only run as a Native agent. Make it a Native agent (runtime: native).`;
    log("docker", why, "error");
    setPhase({ kind: "failed", reason: why });
    notify(why, "warning");
    return true;
}

/** Phase 1's failure: say why ResolveCli failed, in the log and in the pane. */
function cliResolveFailed(err: unknown, log: LogFn, setPhase: (phase: LaunchPhase | null) => void, notify: NonNullable<LaunchFlowOptions["onNotify"]>): void {
    // Route through translateError so typed wire-format errors
    // from ResolveCli render as readable text in the activity
    // log instead of raw JSON like `{"code":"AMX-CLI-001",...}`.
    // Legacy free-text errors pass through unchanged.
    const t = translateError(err);
    // Log the retry hint FIRST so the error line is the most
    // recent entry — reads better in the shell terminal with the
    // error message last, right before the user's eye.
    if (t.retry) log("cli", t.retry, "warn");
    log("cli", `${t.title}: ${t.message}`, "error");
    setPhase({ kind: "failed", reason: t.message });
    // The launch log is not shown, so the pane is told too.
    notify(`${t.title}: ${t.message}`, "warning");
}

export async function runLaunchFlow(opts: LaunchFlowOptions): Promise<LaunchFlowResult> {
    const { blockId, provider, log } = opts;
    const setPhase = opts.setLaunchPhase ?? (() => {});
    const notify = opts.onNotify ?? (() => {});

    if (!provider) {
        log("error", "no provider definition — cannot resolve CLI", "error");
        setPhase({ kind: "failed", reason: "no provider definition" });
        return "fatal";
    }

    setPhase({ kind: "resolving-cli" });
    const oref = MOS.makeORef("block", blockId);

    // Phase 0: Container agents require a container runtime. Reads the
    // shared toolchain-capabilities store (forced fresh, since staleness
    // right before an actual launch is exactly the failure mode being
    // guarded against) rather than its own CLI-on-PATH check — previously
    // this used ResolveCliCommand directly, which only confirms the `docker`
    // binary is on PATH and can't tell the daemon is stopped, so an agent
    // could pass this gate and still fail deeper in container spawn. See
    // docs/retro/RETRO_DOCKER_DETECTION_DIVERGENCE_2026_07_04.md.
    const blockData = MOS.getMuxObjectAtom<Block>(oref)();
    const agentMode = blockData?.meta?.agentMode ?? "host";
    const agentDefinitionId = blockData?.meta?.agentId as string | undefined;
    if (refusedForContainer(provider, agentMode, log, setPhase, notify)) return "fatal";
    // Resolve this agent's ALREADY-BOUND account dir (if any) up front, and
    // use it in place of `authEnv`'s generic provider-default dir for both
    // the meta env below and the auth check in Phase 2. Without this, the
    // mount-time auth check validates the wrong directory for any agent with
    // a real account binding — `ensureProviderAuthDir` (which built `authEnv`) has no
    // way to know which account this specific agent is bound to, so it
    // always resolves the shared default, which can disagree with the
    // per-account dir the real spawn (`inject_identity_env`) uses. See
    // docs/specs/SPEC_AGENT_PANE_MOUNT_AUTH_CHECK_WRONG_DIR_2026_07_31.md.
    //
    // Gated on `authType === "oauth"`, not `authConfigDirEnvVar` truthy —
    // some api-key providers (e.g. Kimi) also populate that field for an
    // unrelated purpose, and the backend deliberately returns no isolated
    // dir for non-oauth providers (codex P2 on PR #2377: calling the
    // OAuth-directory RPC for those anyway logged a spurious "no isolated
    // config dir" error on every mount despite nothing being wrong).
    //
    // Compares canonicalized provider IDs (codex P1 on PR #2377): a link row
    // persisted under a legacy alias (e.g. "claude-code") must still match
    // `provider.id`'s canonical form, the same way the backend spawn
    // resolver already canonicalizes before matching.
    //
    // Reads the account's own stored OAuth dir via GetIdentityAccountCommand
    // rather than `ensureAccountDir`/`identity.ensureaccountdir` (codex P1 on
    // PR #2377): that RPC deterministically reconstructs a dir path from
    // `account_id` + provider instead of reading the account row, so it can
    // return an empty freshly-created directory for an account whose real
    // credential lives at a different, non-canonical stored path (e.g.
    // carried forward from a bundle-era migration) — silently disagreeing
    // with `inject_identity_env`'s actual spawn-time read of `secret_ref.dir`,
    // reintroducing the exact false-"Log in" bug this fix targets.
    //
    // The lookups that don't depend on each other start together: the caller's auth dir, this agent's bound
    // account, and, for a host agent, the CLI itself. Run one after the other, a restart's burst of panes made
    // each of them wait three round trips before its CLI request even left the pane.
    const boundAccount = agentDefinitionId && (provider.authType === "oauth" || provider.id === "agy") ? boundAccountDir(agentDefinitionId, provider.id) : undefined;
    const cliResolve = isContainerAgentMode(agentMode) ? undefined : beginCliResolve(blockId, provider, log), routeLookup = onModelRoute(agentDefinitionId);
    const authEnv = await opts.authEnv;
    let linkedAccountId: string | undefined, linkLookupDone = false, onKey = false, keyInvalid = false, keyService = "", effectiveAuthEnv = authEnv;
    if (boundAccount) {
        linkLookupDone = true;
        const bound = await boundAccount;
        [linkedAccountId, onKey, keyInvalid, keyService] = [bound.accountId, !!bound.key, bound.key === true && bound.keyValid === false, bound.keyService ?? ""];
        if (bound.dir) effectiveAuthEnv = withAccountEnv(provider.id, { ...authEnv, [provider.authConfigDirEnvVar]: bound.dir }, provider.authConfigDirEnvVar);
    }

    if (isContainerAgentMode(agentMode)) {
        log("docker", "container agent — checking for container runtime...");
        if (await containerRuntimeMissing(log, setPhase, notify)) return "fatal";
    }

    // A container agent's CLI is installed inside its container on the first
    // message (container_turn.rs), so there is no host CLI to find, install or
    // run an auth check with. An OAuth provider with no account bound goes to
    // the sign-in prompt, as it does for a host agent; a bound account is
    // trusted here and checked by the backend when the turn starts.
    // Spec: SPEC_CONTAINER_AGENTS_AT_PARITY_2026_10_27.md (P10).
    if (isContainerAgentMode(agentMode)) {
        log("cli", `${provider.displayName} runs inside the container: its CLI is installed there on the first message`);
        if (effectiveAuthEnv && Object.keys(effectiveAuthEnv).length > 0) {
            await RpcApi.SetMetaCommand(TabRpcClient, {
                oref,
                meta: { "cmd:env": { ...blockEnv(blockId), ...effectiveAuthEnv } },
            });
        }
        if (provider.authType === "oauth" && !linkedAccountId && !noSignInResult(provider, blockId, false, await routeLookup)) {
            setPhase({ kind: "first-login" });
            notify(provider.signInHelp ?? `${provider.displayName} needs you to sign in before this agent can start. Sign in to continue.`, "info", "sign-in");
            log("auth", "no account linked: waiting for the user to start a login");
            await markLaunchBlockedOnSignIn(blockId);
            return "auth_failed";
        }
        opts.onAuthCheckResult?.(false);
        if (await runsOnRejectedKey(keyInvalid, provider, blockId, routeLookup)) return stopOnRejectedKey(opts, log, notify, keyService);
        return finishLaunch(opts, log, setPhase, notify, true);
    }

    // Phase 1: CLI Detection / Installation (the request was sent with the other lookups, above)
    const { done: cliDone, unsubscribe: unsubInstall } = cliResolve ?? beginCliResolve(blockId, provider, log);
    let cliResult: ResolveCliResult;
    try {
        cliResult = await cliDone;
    } catch (err: any) {
        unsubInstall();
        cliResolveFailed(err, log, setPhase, notify);
        return "fatal";
    }
    unsubInstall();

    const cliSourceTag = cliResult.source === "installed" ? `installed ${provider.npmPackage || provider.id}` : `found: ${cliResult.cli_path}`;
    log("cli", `${cliSourceTag} (${cliResult.version})${cliResult.source === "local_install" ? " [local install]" : ""}`);

    await writeCliMeta(blockId, cliResult.cli_path, effectiveAuthEnv);

    if (await runsOnRejectedKey(keyInvalid, provider, blockId, routeLookup)) return stopOnRejectedKey(opts, log, notify, keyService);

    // Phase 2: Auth Check → if not authenticated, notify and stop (the user starts login)
    setPhase({ kind: "checking-auth" });
    log("auth", `checking ${provider.cliCommand} authentication...`);
    let needsLogin = false;
    try {
        const authResult = noSignInResult(provider, blockId, onKey, await routeLookup) ?? await checkCliAuth(cliResult.cli_path, provider.authCheckCommand, authCheckEnv(provider, blockId, effectiveAuthEnv), 30000);
        if (authResult.authenticated || (await signedInOnRecheck(cliResult.cli_path, provider, authCheckEnv(provider, blockId, effectiveAuthEnv), log))) {
            const emailPart = authResult.email ? ` as ${authResult.email}` : "";
            const methodPart = authResult.auth_method ? ` (${authResult.auth_method})` : "";
            log("auth", `authenticated${emailPart}${methodPart}`);
            opts.onAuthCheckResult?.(authResult.auth_method === "api key" ? !keyInvalid : true);
        } else {
            needsLogin = true;
        }
    } catch (err: any) {
        log("auth", `check failed: ${err?.message ?? String(err)}`, "warn");
        log("auth", "authentication status unknown — will attempt anyway", "warn");
        opts.onAuthCheckResult?.(false);
    }

    if (needsLogin) {
        // Reuse the account already bound to this agent for this provider,
        // if any — used only to distinguish first-login from auth-expired
        // wording below. A REAL account link can only exist if a prior
        // login completed and got persisted (persistAndLinkAccount/
        // finalizeAccount), unlike blockData?.meta?.["cmd"] (an earlier,
        // broken attempt at this signal — launch code wrote `cmd` into meta
        // unconditionally at agent-CREATION time, before any login ever
        // happens, so it was true on every genuine first-ever login too) (#2304).
        //
        // Already looked up above (`linkLookupDone`) for any oauth-class
        // provider — reuse that result instead of calling
        // ListAgentIdentitiesCommand a second time per mount.
        let existingAccountId: string | undefined = linkedAccountId;
        if (!linkLookupDone && agentDefinitionId) {
            existingAccountId = await linkedAccountFor(agentDefinitionId, provider.id);
        }

        // DELIBERATELY DOES NOT open a browser/terminal here. This function
        // used to call runProviderLogin() automatically the instant an
        // unauthenticated agent was opened — a login window appearing with
        // no click, no warning, and no way to decline. Per direct user
        // instruction (2026-07-27, superseding SPEC_AGENT_PANE_AUTH_
        // NOTIFICATIONS_2026_07_26.md §8 Q2's "notify-then-proceed"
        // decision): the mount-time flow now only ever posts a notification
        // and stops — actually starting a login is exclusively a user
        // action, via the "Log in" button (`agent-view.tsx`) wired to
        // `relogin()` in `useAgentControllerStatus.ts`. See
        // docs/specs/SPEC_AGENT_PANE_AUTH_NOTIFICATIONS_2026_07_26.md §8 Q6
        // for why first-login and auth-expired still get different wording.
        if (existingAccountId) {
            setPhase({ kind: "auth-expired" });
            notify(provider.signInHelp ?? `Your ${provider.displayName} login has expired. Sign in again to continue.`, "warning", "sign-in");
        } else {
            setPhase({ kind: "first-login" });
            notify(provider.signInHelp ?? `${provider.displayName} needs you to sign in before this agent can start. Sign in to continue.`, "info", "sign-in");
        }
        log("auth", "not authenticated — waiting for the user to start a login");
        await markLaunchBlockedOnSignIn(blockId);
        return "auth_failed";
    }

    return finishLaunch(opts, log, setPhase, notify);
}

/** How many more times, and how far apart, a CLI that keeps its own login is asked again after "not signed in". */
const SIGN_IN_RECHECKS = 2;
const SIGN_IN_RECHECK_MS = 1500;

/**
 * A CLI that keeps its own login can fail its sign-in check for a reason that isn't a sign-out:
 * it is replacing itself, or still starting. Ask again before sending the pane to sign-in. A check that
 * throws is left to the caller, which launches as it does for an unknown status.
 */
async function signedInOnRecheck(
    cliPath: string,
    provider: ProviderDefinition,
    authEnv: Record<string, string> | undefined,
    log: LaunchFlowOptions["log"],
): Promise<boolean> {
    if (provider.authType !== "cli-managed") return false;
    for (let i = 0; i < SIGN_IN_RECHECKS; i++) {
        log("auth", `${provider.cliCommand} says it is not signed in; checking again`);
        await new Promise((resolve) => setTimeout(resolve, SIGN_IN_RECHECK_MS));
        if ((await checkCliAuth(cliPath, provider.authCheckCommand, authEnv, 30000)).authenticated) return true;
    }
    return false;
}

/**
 * Begin a container agent's start (image, container, CLI) in the background, so its first message finds it
 * ready. For an agent that has an account to start with: the launch flow once it is ready, and a bind that
 * answers "sign in". srv does nothing for any other agent or for a pane that has run a turn, and the first
 * message's own start-up shares the container's locks, so nothing is done twice.
 */
export function prestartContainerAgent(blockId: string, log: LogFn): void {
    RpcApi.AgentInputCommand(TabRpcClient, { blockid: blockId, message: "", prestart: true }).catch((err: any) =>
        log("container", `pre-start skipped: ${err?.message ?? String(err)}`),
    );
}

/** Write the resolved CLI and its auth env to the pane's block, for AgentInputCommand to spawn with. */
async function writeCliMeta(blockId: string, cliPath: string, effectiveAuthEnv: Record<string, string> | undefined): Promise<void> {
    // cmd:env carries the auth dir the check below validates, or the CLI would fall back to the person's own.
    // Merged, not replaced: a replace dropped the launch's agent id and git identity (every pane mount runs this).
    await RpcApi.SetMetaCommand(TabRpcClient, {
        oref: MOS.makeORef("block", blockId),
        meta: {
            cmd: cliPath,
            ...(effectiveAuthEnv && Object.keys(effectiveAuthEnv).length > 0
                ? { "cmd:env": { ...blockEnv(blockId), ...effectiveAuthEnv } }
                : {}),
        },
    });
}

/** Whether the agent would run on the rejected key: one with its own model server or on a model route does not. */
async function runsOnRejectedKey(rejected: boolean, provider: ProviderDefinition, blockId: string, onRoute: Promise<boolean>): Promise<boolean> {
    return rejected && !usesOwnModelServer(provider.baseUrlEnvVar, blockEnv(blockId)) && !(await onRoute);
}

/** A key already known to be refused starts nothing: the start-up turn would only come back refused. */
async function stopOnRejectedKey(
    { blockId, provider, onAuthCheckResult, onStoppedOnKey }: LaunchFlowOptions,
    log: LaunchFlowOptions["log"],
    notify: NonNullable<LaunchFlowOptions["onNotify"]>,
    keyService: string,
): Promise<LaunchFlowResult> {
    onAuthCheckResult?.(false);
    onStoppedOnKey?.();
    notify(placeText("login.keyRejectedAtLaunch", { provider: keyServiceLabel(keyService || provider.id) }), "info", "sign-in");
    log("auth", "the linked key was rejected: nothing is started");
    await markLaunchBlockedOnSignIn(blockId);
    return "auth_failed";
}

/** Phase 3: register the controller and report how the pane starts (fresh or resumed). */
async function finishLaunch(
    opts: LaunchFlowOptions,
    log: LaunchFlowOptions["log"],
    setPhase: NonNullable<LaunchFlowOptions["setLaunchPhase"]>,
    notify: NonNullable<LaunchFlowOptions["onNotify"]>,
    /** A container agent: once its pane is fresh, begin starting its container so the first message finds it ready. */
    prestartContainer = false,
): Promise<LaunchFlowResult> {
    const { blockId } = opts;
    // Phase 3: Controller Registration
    setPhase({ kind: "verifying" });
    log("controller", "registering subprocess controller...");
    let resumed = false;
    let resyncFailed = false;
    let explained = false;
    try {
        // Seed the PTY at the pane's current width so the agent CLI wraps
        // correctly from its first byte — the backend opens the PTY at this
        // size (shell.rs `pty_size_from_rt_opts`), avoiding the post-spawn
        // resize race. Omitted when the pane isn't laid out yet; the live
        // ResizeObserver in usePtyWidth corrects any later change.
        const rts = await registerController(blockId, { forceRestart: false, termSize: opts.getInitialTermSize?.() });
        const status = rts?.shellprocstatus ?? "init";
        log("controller", `status: ${status}`);
        if (rts) opts.onControllerStatus?.(rts);
        if (status === "init") {
            log("agent", "ready — type a message below to start");
            if (prestartContainer) prestartContainerAgent(blockId, log);
        } else if (status === "done" || status === "running") {
            // "running" means a persistent controller resumed while its
            // process was still alive (possibly mid-turn) — if anything a
            // STRONGER resume signal than "done". Missing this case (as an
            // earlier revision of this file did) left that path completely
            // silent — not just unstyled, no log line at all. reagent P1 on
            // PR #2303 (confirmed real via persistent/spawn.rs's STATUS_RUNNING
            // and useControllerStatusEvents.test.ts).
            resumed = true;
            // "done" and "running" get distinct wording — "previous turn
            // complete" would contradict "running"'s own meaning (the
            // controller may still be alive/mid-turn, not complete).
            log(
                "agent",
                status === "running"
                    ? "resuming a controller that's still alive — send a message to continue"
                    : "previous turn complete — send a message to continue",
            );
        }
    } catch (err: any) {
        // Don't follow a real resync failure with the generic "ready" message —
        // that previously masked every resync error (including the commit-
        // pressure admission gate's "memory full" refusal) with a misleading
        // all-clear a line later. Surface the actual failure at "error" so it's
        // the last, most visible line in the panel. `resumed` stays false here
        // (unknown, not confirmed) — fresh-ready's wording is the safer default
        // when the resync itself failed to tell us which case this is.
        log("controller", `resync failed: ${err?.message ?? String(err)}`, "error");
        resyncFailed = true;
        // A refusal every send will meet and explain (a billing guard, say): reopening the pane would not help, so the
        // general warning below is not given for it.
        explained = explainsItself(err?.message ?? String(err));
    }

    // reagent P1 on PR #2304: this used to fall through to the cheerful
    // ready/resumed-ready notification below even when the try block above
    // threw — exactly the misrepresentation the comment above claims to
    // avoid. `resyncFailed` breaks that fallthrough. The function's return
    // value stays "success" (unchanged pre-existing contract for this path —
    // widening it to a new failure variant is a bigger, separate change);
    // this only stops the visible notification from lying about it.
    if (resyncFailed) {
        setPhase({ kind: "fresh-ready" });
        if (!explained) notify("Something went wrong finishing setup — if the agent doesn't respond, try reopening this pane.", "warning");
    } else if (resumed) {
        // No transcript notification here (reagent P1 on #2420 / #6191a1928
        // precedent): "Resumed — continuing where you left off" narrated
        // nothing the user couldn't already see (the prior turn's own
        // history is right there) and rendered with "info" style's empty
        // prefix, indistinguishable from the agent's own words. `setPhase`
        // still fires — `resumed-ready` currently renders no footer label
        // either (formatPhaseLabel returns null for it), but keeping the
        // state transition intact costs nothing and leaves a hook for a
        // future non-transcript indicator if one is wanted later.
        setPhase({ kind: "resumed-ready" });
    } else {
        // Same rationale — "Ready — type a message to start" narrated the
        // empty composer sitting right below it.
        setPhase({ kind: "fresh-ready" });
    }
    return "success";
}
