// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Claude sign-in's session: finding the CLI, running the login (in-app, then the terminal if asked), and cancelling it. */

import { translateError } from "@/app/errors/translate";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { ensureProviderAuthDir } from "@/app/view/agent/agent-launch-env";
import { loginBackend } from "@/app/view/agent/flows/login-backend";
import { withLoginWindow } from "@/app/view/agent/flows/login-window";
import { runProviderLogin, type ProviderLoginOutcome } from "@/app/view/agent/flows/run-provider-login";
import { agentInstallSession, onAgentInstallDone, watchAgentInstall } from "@/app/view/agent/install-sessions";
import type { ProviderDefinition } from "@/app/view/agent/providers/types";
import { applyOutcome, confirmLink, needsLinkCheck } from "./provider-login-finish";
import { loginProviderOf } from "./provider-login-model";
import type { LoginState } from "./provider-login-state";

/** The panel's error line. A missing CLI omits the hint that points at the agent picker. */
function reportLoginError(s: LoginState, e: unknown): void {
    const t = translateError(e);
    if (t.code === "AMX-CLI-001") {
        s.setNeedsInstall(true);
        s.setError(`${t.title}: ${t.message}`);
        return;
    }
    s.setNeedsInstall(false);
    s.setError(`${t.title}: ${t.message}${t.retry ? ` — ${t.retry}` : ""}`);
}

/** Install the CLI from this panel, then try the sign-in again. Watching keeps the picker toast quiet while the panel is open. */
function installMissingCli(s: LoginState, provider: ProviderDefinition, retry: () => void): void {
    if (s.inFlight()) return;
    s.installing = true;
    s.setInFlight(true);
    s.setError(null);
    const unwatch = watchAgentInstall(provider.id);
    let settled = false;
    const stop = () => {
        if (settled) return;
        settled = true;
        off();
        unwatch();
        s.releaseInstallWatch = null;
    };
    const off = onAgentInstallDone(provider.id, (ok) => {
        stop();
        s.installing = false;
        if (s.cancelled) {
            s.setInFlight(false);
            return;
        }
        if (!ok) {
            s.setInFlight(false);
            s.setNeedsInstall(true);
            s.setError(`${provider.displayName} didn't install.`);
            return;
        }
        s.setNeedsInstall(false);
        s.setInFlight(false);
        retry();
    });
    s.releaseInstallWatch = stop;
    void agentInstallSession(provider.id).start();
}

/** The CLI's path, or null after saying why it couldn't be found. */
async function resolveCliPath(s: LoginState): Promise<string | null> {
    const provider = loginProviderOf(s.props);
    try {
        const r = await RpcApi.ResolveCliCommand(
            TabRpcClient,
            {
                provider_id: provider.id,
                cli_command: provider.cliCommand,
                npm_package: provider.npmPackage,
                pinned_version: provider.pinnedVersion,
                windows_install_command: provider.windowsInstallCommand,
                unix_install_command: provider.unixInstallCommand,
            },
            { timeout: 120000 },
        );
        return r.cli_path;
    } catch (e) {
        reportLoginError(s, e);
        return null;
    }
}

/** The login's environment, or null after saying why the auth directory couldn't be made. */
async function buildAuthEnv(s: LoginState): Promise<Record<string, string> | null> {
    const provider = loginProviderOf(s.props);
    const authEnv: Record<string, string> = {};
    if (!provider.authConfigDirEnvVar) return authEnv;
    try {
        authEnv[provider.authConfigDirEnvVar] = await ensureProviderAuthDir(provider.id);
    } catch (e) {
        s.setError((e as Error)?.message ?? String(e));
        return null;
    }
    return authEnv;
}

export function createLoginSession(s: LoginState) {
    const props = s.props;
    const provider = loginProviderOf(props);

    const runAttempt = async (cliPath: string, authEnv: Record<string, string>, skipTier1: boolean) =>
        runProviderLogin({
            provider,
            cliPath,
            authEnv,
            // Prefer the account THIS panel already minted/persisted
            // (registeredAccountId, set by onAccountRegistered below) over the
            // original prop. Without this, clicking Retry after a link-
            // verification failure (the account persisted fine, but confirming
            // its link to this agent failed) re-ran with the stale
            // props.existingAccountId — undefined for Connectors' bare Connect —
            // minting a SECOND fresh account and orphaning the first one, which
            // is already a real, credentialed Claude account. Falls back to
            // props.existingAccountId when nothing has been registered yet
            // (the ordinary first-attempt / non-persist-failure retries) (#2414).
            existingAccountId: s.registeredAccountId ?? props.existingAccountId,
            addAccount: true,
            linkTarget: props.linkTarget,
            // The in-app tier 1 runs first; "Use terminal instead" re-runs
            // with it skipped.
            skipTier1,
            allowTerminalFallback: skipTier1 || provider.headlessLoginUrlUnsupported === true,
            awaitTier1Completion: true,
            setAuthUrl: (url) => {
                s.setAuthUrl(url ?? undefined);
                if (url) s.setPhase("waiting-authorize");
            },
            log: (_cat, msg) => console.log(`[provider-login] ${msg}`),
            isCancelled: () => s.cancelled || s.terminalRequested,
            onAccountRegistered: (accountId) => {
                s.registeredAccountId = accountId;
            },
            onTierChange: (event) => {
                if (event.tier === "inapp-waiting") s.setPhase("waiting-authorize");
                else if (event.tier === "fallback") s.setPhase("fallback");
                else s.setPhase("terminal-polling");
            },
        });

    const startFlow = async () => {
        if (s.inFlight()) return;
        s.setInFlight(true);
        s.installing = false;
        s.setError(null);
        s.setNeedsInstall(false);
        s.setPhase("starting");
        try {
            const cliPath = await resolveCliPath(s);
            if (cliPath == null) return;
            const authEnv = await buildAuthEnv(s);
            if (authEnv == null) return;
            if (s.cancelled) return;

            let outcome: ProviderLoginOutcome = await runAttempt(cliPath, authEnv, false);
            if (
                (outcome === "inapp-timeout" || outcome === "inapp-ended" || outcome === "browser-unavailable") &&
                s.terminalRequested &&
                !s.cancelled
            ) {
                // "Use terminal instead" was asked for during the in-app tier:
                // release the request and re-run with the terminal.
                s.terminalRequested = false;
                s.setPhase("fallback");
                outcome = await runAttempt(cliPath, authEnv, true);
            }
            if (s.cancelled) return;
            const linkConfirmed = needsLinkCheck(s, outcome) ? await confirmLink(s) : true;
            applyOutcome(s, outcome, linkConfirmed);
        } catch (e) {
            // runAttempt (runProviderLogin) can REJECT outright — e.g. the PTY
            // child fails to spawn, or an IPC call errors — not just resolve to
            // a failure outcome string. Without this catch the rejection
            // escaped `void start()`'s fire-and-forget call as an unhandled
            // rejection, leaving the panel stuck on its starting phase forever
            // with no error shown and no Retry button (#2410).
            loginBackend().cancel().catch(() => {});
            reportLoginError(s, e);
        } finally {
            s.setInFlight(false);
        }
    };

    // The login's window opens inside the click (its URL comes later), and is
    // closed on every way out of the flow if no URL used it (login-window.ts).
    const start = () => (s.inFlight() ? Promise.resolve() : withLoginWindow(provider, startFlow));

    const onCancel = () => {
        s.cancelled = true;
        loginBackend().cancel().catch(() => {});
        props.onClose();
    };

    const useTerminal = () => {
        s.terminalRequested = true;
        s.setPhase("fallback");
    };

    const install = () => installMissingCli(s, provider, start);

    return { start, onCancel, useTerminal, install };
}

export type LoginSession = ReturnType<typeof createLoginSession>;
