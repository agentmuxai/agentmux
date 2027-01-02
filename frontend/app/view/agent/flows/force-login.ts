// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * forceProviderLogin — run a provider OAuth login UNCONDITIONALLY, bypassing
 * the `CheckCliAuth` status check.
 *
 * Why bypass the check: `claude auth status` (and equivalents) only confirm a
 * credential is PRESENT, not that it's still VALID. An expired/revoked token
 * still reports "authenticated", so the agent 401s on every real API call while
 * the status check insists everything is fine (the false-positive that made
 * "Login Again" do nothing — SPEC_REAUTH_FROM_AUTH_ERROR §11). When the user
 * explicitly asks to re-login (the failure banner / inline-error "Login Again",
 * or the `/login` command) we KNOW the token is bad, so we must force a fresh
 * OAuth instead of trusting the check.
 *
 * Opens the OAuth in the system browser (with an in-app browser pane as a
 * fallback; in sign-in test mode, in a browser pane the agent owns) and surfaces
 * the URL via `setAuthUrl` so the auth box appears above the composer with the URL + paste-the-code input. The running persistent
 * agent re-reads its credential per request, so it picks up the fresh token on
 * the next message — no controller restart required.
 *
 * Deliberately does NOT run the `CheckCliAuth` success-poll the gated launch
 * flow uses: with a present-but-expired token the poll would "succeed" on the
 * first tick and reap the in-flight login CLI before the user finishes.
 */

import { openOAuthBrowserPane } from "./open-oauth-pane";
import { loginBackend, loginRunsHere } from "./login-backend";
import { accountLoginArgs } from "./agy-account";
import { agentOfLogin, signInTestMode } from "./test-mode-login";
import type { ProviderDefinition } from "../providers";
import type { LogFn } from "../../../agent-model/types";

export interface ForceLoginParams {
    provider: Pick<
        ProviderDefinition,
        "id" | "authLoginCommand" | "authCheckCommand" | "requiresLoginTty" | "authConfigDirEnvVar" | "loginEnterFirst" | "loginOpensBrowser"
    >;
    /** A container agent's pane: its harness's sign-in runs in that agent's container (srv's `auth.start`), not on this computer. */
    containerBlockId?: string;
    /** Resolved CLI path (from block meta `cmd`, set at launch). */
    cliPath: string;
    /** Auth env (e.g. CLAUDE_CONFIG_DIR) — from block meta `cmd:env`. */
    authEnv: Record<string, string>;
    setAuthUrl: (url: string | null) => void;
    log: LogFn;
    /** Polled right before opening a browser/pane for a captured URL —
     *  `runCliLogin` can take up to the 15s capture window, during which
     *  the user may have clicked Cancel or "Use terminal instead". Without
     *  this check, an already-abandoned attempt could still pop a browser
     *  window open after the fact (reagent P2 on PR #2410). Optional:
     *  callers with no cancellation concept (e.g. a one-shot `/login`) can
     *  omit it. */
    isCancelled?: () => boolean;
    /** This sign-in's id (login-owner.ts), which its cancel names. */
    loginId?: string;
}

/**
 * Outcome of a forced login attempt. "no-url" means the CLI produced no
 * scrapeable OAuth URL — nothing was opened, and the CALLER must surface a
 * user-visible error pointing at the reliable recovery paths (the silent
 * warn-only branch here is how "Login Again" became a dead button —
 * retro-agent-auth-relogin-noop-2026-07-01 §5.1). "superseded": a newer login
 * (or a cancel) took the login slot while this one started; the slot isn't this
 * caller's any more, so it must not cancel it or fall back.
 */
export type ForceLoginOutcome = "opened" | "no-url" | "superseded";

export async function forceProviderLogin(p: ForceLoginParams): Promise<ForceLoginOutcome> {
    const { provider, cliPath, authEnv, setAuthUrl, log, isCancelled } = p;
    log("auth", "re-login: forcing a fresh OAuth (bypassing the auth-status check)…");

    // Sign-in test mode: a login for a named agent opens in that agent's own browser pane (test-mode-login.ts).
    const testAgent = signInTestMode() ? agentOfLogin(authEnv) : undefined;
    // Claude Code's own page finishes the sign-in by itself; the link it prints ends in a code to paste. So where its
    // page reaches the person, it is the only one. In test mode it is told not to open it (`BROWSER` opens nothing).
    const cliOpens = !!provider.loginOpensBrowser && loginRunsHere(p.containerBlockId);
    const started = await loginBackend().start({
        providerId: provider.id,
        cliPath,
        loginArgs: accountLoginArgs(provider.id, provider.authLoginCommand, authEnv, provider.authConfigDirEnvVar),
        checkArgs: provider.authCheckCommand,
        authEnv: cliOpens && testAgent ? { ...authEnv, BROWSER: "true" } : authEnv,
        requiresTty: provider.requiresLoginTty ?? false,
        enterFirst: provider.loginEnterFirst,
        authConfigDirEnvVar: provider.authConfigDirEnvVar,
        containerBlockId: p.containerBlockId,
        loginId: p.loginId,
    });
    if (started && "superseded" in started) {
        log("auth", "a newer sign-in replaced this one");
        return "superseded";
    }
    const signIn = started && "url" in started ? started : null;
    const url = signIn?.url ?? null;

    if (url) {
        if (isCancelled?.()) {
            // The attempt was abandoned while runCliLogin was still
            // capturing (up to 15s) — don't pop a browser/pane open for a
            // login the user already walked away from. Still returns
            // "opened" (NOT "no-url"): a caller using the awaited in-app
            // session (runProviderLogin's awaitTier1Completion) relies on
            // that outcome to reach pollForInAppLoginCompletion, whose OWN
            // isCancelled check (its very first statement) is what
            // produces the correct "inapp-timeout" — routing through
            // "no-url" here instead would fall through to tiers 2/3
            // running anyway, which is wrong for an explicit cancel.
            log("auth", "login was cancelled before a browser could be opened", "warn");
            return "opened";
        }
        if (signIn?.deviceCode) {
            log("auth", `enter the code ${signIn.deviceCode} on the sign-in page`);
        }
        setAuthUrl(url);
        const opened = cliOpens && !testAgent ? "cli" : await openOAuthBrowserPane(url, testAgent);
        if (opened === "cli") {
            log("auth", "the sign-in page opens in your browser; if none does, use Open link in the box above");
        } else if (opened === "pane") {
            log("auth", "opened login in an in-app browser pane — complete login there");
        } else if (opened === "external") {
            log("auth", "opened login in your system browser — complete login there");
        } else {
            log("auth", "could not open a browser; copy the URL from the box above and open it manually", "warn");
        }
        log("auth", "after you finish, just send your message again — the agent will use the new token");
        return "opened";
    }
    // No URL captured — the CLI either crashed at spawn or runs a login TUI
    // that prints no parseable URL (e.g. Claude Code ≤2.1.183; the pinned
    // 2.1.198+ DOES print one — SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md
    // §2 — so hitting this for Claude today means an older/odd CLI, and the
    // behavior-gate falls through to runProviderLogin's tiers 2/3). Nothing
    // opened.
    log("auth", "no login URL captured from the CLI — nothing was opened", "warn");
    return "no-url";
}
